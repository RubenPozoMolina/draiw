use std::path::Path;

use log::{debug, warn};
use serde_json::{Value, json};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};

use crate::error::{DraiwError, Result};

pub const PROTOCOL_VERSION: u64 = 1;

const METHOD_NOT_FOUND: i64 = -32601;

/// The result of a completed prompt turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptOutcome {
    pub stop_reason: String,
    pub message: String,
}

impl PromptOutcome {
    pub fn ensure_end_of_turn(&self) -> Result<()> {
        match self.stop_reason.as_str() {
            "end_turn" => Ok(()),
            other => Err(DraiwError::PromptNotCompleted(other.to_string())),
        }
    }
}

/// Minimal Agent Client Protocol client speaking newline-delimited JSON-RPC.
///
/// It handles one request at a time, which is all a one-shot drawing needs.
pub struct AcpClient<R, W> {
    reader: R,
    writer: W,
    next_request_id: u64,
}

impl<R, W> AcpClient<R, W>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    pub fn new(reader: R, writer: W) -> Self {
        Self {
            reader,
            writer,
            next_request_id: 1,
        }
    }

    pub async fn initialize(&mut self) -> Result<()> {
        let params = json!({
            "protocolVersion": PROTOCOL_VERSION,
            "clientCapabilities": {},
            "clientInfo": {
                "name": env!("CARGO_PKG_NAME"),
                "version": env!("CARGO_PKG_VERSION"),
            },
        });
        let result = self.request("initialize", params, &mut |_| {}).await?;
        let version = result
            .get("protocolVersion")
            .and_then(Value::as_u64)
            .ok_or(DraiwError::MissingField("protocolVersion"))?;
        if version != PROTOCOL_VERSION {
            return Err(DraiwError::UnsupportedProtocolVersion(version));
        }
        Ok(())
    }

    pub async fn new_session(&mut self, working_directory: &Path) -> Result<String> {
        let params = json!({
            "cwd": working_directory,
            "mcpServers": [],
        });
        let result = self.request("session/new", params, &mut |_| {}).await?;
        result
            .get("sessionId")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or(DraiwError::MissingField("sessionId"))
    }

    pub async fn prompt(&mut self, session_id: &str, text: &str) -> Result<PromptOutcome> {
        let params = json!({
            "sessionId": session_id,
            "prompt": [{ "type": "text", "text": text }],
        });
        let mut message = String::new();
        let result = self
            .request("session/prompt", params, &mut |notification| {
                if let Some(chunk) = Self::agent_message_chunk(notification) {
                    message.push_str(chunk);
                }
            })
            .await?;
        let stop_reason = result
            .get("stopReason")
            .and_then(Value::as_str)
            .ok_or(DraiwError::MissingField("stopReason"))?
            .to_string();
        Ok(PromptOutcome {
            stop_reason,
            message,
        })
    }

    fn agent_message_chunk(notification: &Value) -> Option<&str> {
        if notification.get("method")?.as_str()? != "session/update" {
            return None;
        }
        let update = notification.get("params")?.get("update")?;
        if update.get("sessionUpdate")?.as_str()? != "agent_message_chunk" {
            return None;
        }
        let content = update.get("content")?;
        if content.get("type")?.as_str()? != "text" {
            return None;
        }
        content.get("text")?.as_str()
    }

    async fn request(
        &mut self,
        method: &str,
        params: Value,
        on_notification: &mut dyn FnMut(&Value),
    ) -> Result<Value> {
        let id = self.next_request_id;
        self.next_request_id += 1;
        self.send(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))
            .await?;

        loop {
            let message = self.read_message().await?;
            let has_method = message.get("method").is_some();
            let message_id = message.get("id");
            match (has_method, message_id) {
                (true, Some(request_id)) => {
                    let request_id = request_id.clone();
                    self.answer_agent_request(request_id, &message).await?;
                }
                (true, None) => on_notification(&message),
                (false, Some(response_id)) if response_id == &json!(id) => {
                    return Self::response_result(method, &message);
                }
                _ => debug!("ignoring unexpected message: {message}"),
            }
        }
    }

    fn response_result(method: &str, response: &Value) -> Result<Value> {
        if let Some(error) = response.get("error") {
            return Err(DraiwError::AgentError {
                method: method.to_string(),
                code: error.get("code").and_then(Value::as_i64).unwrap_or(0),
                message: error
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown error")
                    .to_string(),
            });
        }
        response
            .get("result")
            .cloned()
            .ok_or(DraiwError::MissingField("result"))
    }

    async fn answer_agent_request(&mut self, id: Value, request: &Value) -> Result<()> {
        let method = request
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let response = match method {
            "session/request_permission" => {
                warn!("denying a permission request: drawing needs no tools");
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": { "outcome": { "outcome": "cancelled" } },
                })
            }
            _ => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": METHOD_NOT_FOUND, "message": format!("method not supported: {method}") },
            }),
        };
        self.send(&response).await
    }

    async fn send(&mut self, message: &Value) -> Result<()> {
        debug!("-> {message}");
        let mut line = serde_json::to_vec(message)?;
        line.push(b'\n');
        self.writer.write_all(&line).await?;
        self.writer.flush().await?;
        Ok(())
    }

    async fn read_message(&mut self) -> Result<Value> {
        loop {
            let mut line = String::new();
            if self.reader.read_line(&mut line).await? == 0 {
                return Err(DraiwError::ConnectionClosed);
            }
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            match serde_json::from_str(line) {
                Ok(message) => {
                    debug!("<- {message}");
                    return Ok(message);
                }
                Err(error) => warn!("skipping non-JSON line from agent ({error}): {line}"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{BufReader, DuplexStream, ReadHalf, WriteHalf, split};

    type TestClient = AcpClient<BufReader<ReadHalf<DuplexStream>>, WriteHalf<DuplexStream>>;
    type ServerReader = BufReader<ReadHalf<DuplexStream>>;
    type ServerWriter = WriteHalf<DuplexStream>;

    fn connected_pair() -> (TestClient, ServerReader, ServerWriter) {
        let (client_end, server_end) = tokio::io::duplex(64 * 1024);
        let (client_read, client_write) = split(client_end);
        let (server_read, server_write) = split(server_end);
        (
            AcpClient::new(BufReader::new(client_read), client_write),
            BufReader::new(server_read),
            server_write,
        )
    }

    async fn read_request(reader: &mut ServerReader) -> Value {
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        serde_json::from_str(&line).unwrap()
    }

    async fn write_line(writer: &mut ServerWriter, value: Value) {
        let mut line = value.to_string();
        line.push('\n');
        writer.write_all(line.as_bytes()).await.unwrap();
    }

    #[tokio::test]
    async fn initializes_and_creates_session() {
        let (mut client, mut reader, mut writer) = connected_pair();
        let server = tokio::spawn(async move {
            let init = read_request(&mut reader).await;
            assert_eq!(init["method"], "initialize");
            assert_eq!(init["params"]["protocolVersion"], PROTOCOL_VERSION);
            write_line(
                &mut writer,
                json!({"jsonrpc":"2.0","id":init["id"],"result":{"protocolVersion":1}}),
            )
            .await;

            let session = read_request(&mut reader).await;
            assert_eq!(session["method"], "session/new");
            assert_eq!(session["params"]["cwd"], "/tmp/work");
            write_line(
                &mut writer,
                json!({"jsonrpc":"2.0","id":session["id"],"result":{"sessionId":"s-1"}}),
            )
            .await;
        });

        client.initialize().await.unwrap();
        let session_id = client.new_session(Path::new("/tmp/work")).await.unwrap();
        assert_eq!(session_id, "s-1");
        server.await.unwrap();
    }

    #[tokio::test]
    async fn rejects_unsupported_protocol_version() {
        let (mut client, mut reader, mut writer) = connected_pair();
        tokio::spawn(async move {
            let init = read_request(&mut reader).await;
            write_line(
                &mut writer,
                json!({"jsonrpc":"2.0","id":init["id"],"result":{"protocolVersion":7}}),
            )
            .await;
        });

        assert!(matches!(
            client.initialize().await,
            Err(DraiwError::UnsupportedProtocolVersion(7))
        ));
    }

    #[tokio::test]
    async fn collects_streamed_chunks_and_denies_permissions() {
        let (mut client, mut reader, mut writer) = connected_pair();
        let server = tokio::spawn(async move {
            let prompt = read_request(&mut reader).await;
            assert_eq!(prompt["method"], "session/prompt");
            assert_eq!(prompt["params"]["prompt"][0]["text"], "draw");

            for text in ["<svg>", "</svg>"] {
                write_line(
                    &mut writer,
                    json!({"jsonrpc":"2.0","method":"session/update","params":{
                        "sessionId":"s-1",
                        "update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":text}}
                    }}),
                )
                .await;
            }
            write_line(
                &mut writer,
                json!({"jsonrpc":"2.0","id":99,"method":"session/request_permission","params":{}}),
            )
            .await;
            let permission_reply = read_request(&mut reader).await;
            assert_eq!(permission_reply["id"], 99);
            assert_eq!(permission_reply["result"]["outcome"]["outcome"], "cancelled");

            write_line(
                &mut writer,
                json!({"jsonrpc":"2.0","id":prompt["id"],"result":{"stopReason":"end_turn"}}),
            )
            .await;
        });

        let outcome = client.prompt("s-1", "draw").await.unwrap();
        assert_eq!(outcome.message, "<svg></svg>");
        outcome.ensure_end_of_turn().unwrap();
        server.await.unwrap();
    }

    #[tokio::test]
    async fn surfaces_agent_errors() {
        let (mut client, mut reader, mut writer) = connected_pair();
        tokio::spawn(async move {
            let request = read_request(&mut reader).await;
            write_line(
                &mut writer,
                json!({"jsonrpc":"2.0","id":request["id"],"error":{"code":-32000,"message":"no model configured"}}),
            )
            .await;
        });

        match client.prompt("s-1", "draw").await {
            Err(DraiwError::AgentError { code, message, .. }) => {
                assert_eq!(code, -32000);
                assert_eq!(message, "no model configured");
            }
            other => panic!("unexpected result: {other:?}"),
        }
    }

    #[tokio::test]
    async fn reports_closed_connection() {
        let (mut client, reader, writer) = connected_pair();
        drop((reader, writer));
        assert!(client.prompt("s-1", "draw").await.is_err());
    }

    #[test]
    fn non_end_turn_stop_reason_is_an_error() {
        let outcome = PromptOutcome {
            stop_reason: "cancelled".into(),
            message: String::new(),
        };
        assert!(matches!(
            outcome.ensure_end_of_turn(),
            Err(DraiwError::PromptNotCompleted(reason)) if reason == "cancelled"
        ));
    }
}
