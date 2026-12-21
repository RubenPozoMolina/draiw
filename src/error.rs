use std::io;
use std::path::PathBuf;

use thiserror::Error;

pub type Result<T> = std::result::Result<T, DraiwError>;

#[derive(Debug, Error)]
pub enum DraiwError {
    #[error("failed to start the agent process `{command}`: {source}")]
    AgentSpawn { command: String, source: io::Error },

    #[error("agent process does not expose stdin/stdout pipes")]
    MissingAgentPipes,

    #[error("I/O error while talking to the agent: {0}")]
    Io(#[from] io::Error),

    #[error("agent sent a malformed message: {0}")]
    MalformedMessage(#[from] serde_json::Error),

    #[error("agent closed the connection before answering")]
    ConnectionClosed,

    #[error("agent returned an error for `{method}` (code {code}): {message}")]
    AgentError {
        method: String,
        code: i64,
        message: String,
    },

    #[error("agent uses unsupported ACP protocol version {0}")]
    UnsupportedProtocolVersion(u64),

    #[error("agent response is missing the field `{0}`")]
    MissingField(&'static str),

    #[error("agent did not finish within {0} seconds")]
    Timeout(u64),

    #[error("agent stopped without finishing the drawing (stop reason: {0})")]
    PromptNotCompleted(String),

    #[error("agent response does not contain an SVG document")]
    SvgNotFound,

    #[error("agent produced an invalid SVG document: {0}")]
    InvalidSvg(String),

    #[error("prompt must not be empty")]
    EmptyPrompt,

    #[error("failed to write `{path}`: {source}")]
    OutputWrite { path: PathBuf, source: io::Error },
}
