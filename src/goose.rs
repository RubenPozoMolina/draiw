use std::process::Stdio;

use log::info;
use tokio::io::BufReader;
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

use crate::acp::AcpClient;
use crate::error::{DraiwError, Result};

pub type GooseClient = AcpClient<BufReader<ChildStdout>, ChildStdin>;

/// A running `goose acp` subprocess and the ACP client attached to its pipes.
pub struct GooseProcess {
    child: Child,
}

impl GooseProcess {
    pub fn spawn(command: &str) -> Result<(Self, GooseClient)> {
        info!("starting `{command} acp`");
        let mut child = Command::new(command)
            .arg("acp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .kill_on_drop(true)
            .spawn()
            .map_err(|source| DraiwError::AgentSpawn {
                command: command.to_string(),
                source,
            })?;
        let stdin = child.stdin.take().ok_or(DraiwError::MissingAgentPipes)?;
        let stdout = child.stdout.take().ok_or(DraiwError::MissingAgentPipes)?;
        Ok((Self { child }, AcpClient::new(BufReader::new(stdout), stdin)))
    }

    pub async fn shutdown(mut self) {
        if let Err(error) = self.child.kill().await {
            log::debug!("agent process already stopped: {error}");
        }
    }
}
