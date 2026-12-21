use std::path::{Path, PathBuf};
use std::time::Duration;

use log::info;
use tokio::io::{AsyncBufRead, AsyncWrite};
use tokio::time::timeout;

use crate::acp::AcpClient;
use crate::error::{DraiwError, Result};
use crate::goose::GooseProcess;
use crate::prompt::PromptBuilder;
use crate::svg::SvgExtractor;

/// A request to draw an image and save it as an SVG file.
#[derive(Debug, Clone)]
pub struct DrawRequest {
    pub output_path: PathBuf,
    pub prompt: String,
}

/// Drives an ACP agent to turn a text prompt into an SVG file.
pub struct SvgGenerator {
    working_directory: PathBuf,
    time_limit: Duration,
}

impl SvgGenerator {
    pub fn new(working_directory: PathBuf, time_limit: Duration) -> Self {
        Self {
            working_directory,
            time_limit,
        }
    }

    /// Starts `goose acp`, draws the image and writes it to the requested path.
    pub async fn draw_with_goose(&self, goose_command: &str, request: &DrawRequest) -> Result<()> {
        let (process, mut client) = GooseProcess::spawn(goose_command)?;
        let outcome = self.draw(&mut client, request).await;
        process.shutdown().await;
        outcome
    }

    pub async fn draw<R, W>(
        &self,
        client: &mut AcpClient<R, W>,
        request: &DrawRequest,
    ) -> Result<()>
    where
        R: AsyncBufRead + Unpin,
        W: AsyncWrite + Unpin,
    {
        let instruction = PromptBuilder::build(&request.prompt)?;
        let svg = timeout(self.time_limit, self.request_svg(client, &instruction))
            .await
            .map_err(|_| DraiwError::Timeout(self.time_limit.as_secs()))??;
        Self::write_svg(&request.output_path, &svg).await
    }

    async fn request_svg<R, W>(
        &self,
        client: &mut AcpClient<R, W>,
        instruction: &str,
    ) -> Result<String>
    where
        R: AsyncBufRead + Unpin,
        W: AsyncWrite + Unpin,
    {
        client.initialize().await?;
        let session_id = client.new_session(&self.working_directory).await?;
        info!("session {session_id} created, waiting for the drawing");
        let outcome = client.prompt(&session_id, instruction).await?;
        outcome.ensure_end_of_turn()?;
        SvgExtractor::extract(&outcome.message)
    }

    async fn write_svg(path: &Path, svg: &str) -> Result<()> {
        let write_error = |source| DraiwError::OutputWrite {
            path: path.to_path_buf(),
            source,
        };
        if let Some(parent) = path.parent().filter(|parent| !parent.as_os_str().is_empty()) {
            tokio::fs::create_dir_all(parent).await.map_err(write_error)?;
        }
        tokio::fs::write(path, svg).await.map_err(write_error)?;
        info!("saved {}", path.display());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, split};

    const SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect width="10" height="10"/></svg>"#;

    /// Spawns a scripted agent that answers the prompt with `reply`.
    fn fake_agent(
        reply: String,
        stop_reason: &'static str,
    ) -> AcpClient<impl AsyncBufRead + Unpin, impl AsyncWrite + Unpin> {
        let (client_end, server_end) = tokio::io::duplex(64 * 1024);
        let (client_read, client_write) = split(client_end);
        let (server_read, mut server_write) = split(server_end);
        tokio::spawn(async move {
            let mut lines = BufReader::new(server_read).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let request: Value = serde_json::from_str(&line).unwrap();
                let result = match request["method"].as_str().unwrap() {
                    "initialize" => json!({"protocolVersion": 1}),
                    "session/new" => json!({"sessionId": "s-1"}),
                    _ => {
                        let update = json!({"jsonrpc":"2.0","method":"session/update","params":{
                            "sessionId":"s-1",
                            "update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":reply}}
                        }});
                        server_write
                            .write_all(format!("{update}\n").as_bytes())
                            .await
                            .unwrap();
                        json!({"stopReason": stop_reason})
                    }
                };
                let response = json!({"jsonrpc":"2.0","id":request["id"],"result":result});
                server_write
                    .write_all(format!("{response}\n").as_bytes())
                    .await
                    .unwrap();
            }
        });
        AcpClient::new(BufReader::new(client_read), client_write)
    }

    fn generator() -> SvgGenerator {
        SvgGenerator::new(PathBuf::from("/tmp"), Duration::from_secs(5))
    }

    #[tokio::test]
    async fn writes_svg_returned_by_agent_creating_parent_directories() {
        let directory = tempfile::tempdir().unwrap();
        let output_path = directory.path().join("nested/drawing.svg");
        let mut client = fake_agent(format!("```svg\n{SVG}\n```"), "end_turn");
        let request = DrawRequest {
            output_path: output_path.clone(),
            prompt: "a black square".into(),
        };

        generator().draw(&mut client, &request).await.unwrap();

        assert_eq!(std::fs::read_to_string(output_path).unwrap(), SVG);
    }

    #[tokio::test]
    async fn fails_without_writing_when_agent_replies_without_svg() {
        let directory = tempfile::tempdir().unwrap();
        let output_path = directory.path().join("drawing.svg");
        let mut client = fake_agent("Sorry, I cannot.".into(), "end_turn");
        let request = DrawRequest {
            output_path: output_path.clone(),
            prompt: "a cat".into(),
        };

        let result = generator().draw(&mut client, &request).await;

        assert!(matches!(result, Err(DraiwError::SvgNotFound)));
        assert!(!output_path.exists());
    }

    #[tokio::test]
    async fn fails_when_agent_does_not_end_the_turn() {
        let directory = tempfile::tempdir().unwrap();
        let mut client = fake_agent(SVG.into(), "max_tokens");
        let request = DrawRequest {
            output_path: directory.path().join("drawing.svg"),
            prompt: "a cat".into(),
        };

        let result = generator().draw(&mut client, &request).await;

        assert!(matches!(result, Err(DraiwError::PromptNotCompleted(_))));
    }

    #[tokio::test]
    async fn rejects_blank_prompt_before_contacting_agent() {
        let mut client = fake_agent(SVG.into(), "end_turn");
        let request = DrawRequest {
            output_path: PathBuf::from("unused.svg"),
            prompt: "  ".into(),
        };

        let result = generator().draw(&mut client, &request).await;

        assert!(matches!(result, Err(DraiwError::EmptyPrompt)));
    }
}
