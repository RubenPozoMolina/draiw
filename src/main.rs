use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use clap::Parser;
use draiw::error::Result;
use draiw::generator::{DrawRequest, SvgGenerator};
use log::error;

/// Draw an SVG image from a text prompt using goose over ACP.
#[derive(Debug, Parser)]
#[command(version, about)]
struct Cli {
    /// Path of the SVG file to create
    path: PathBuf,

    /// Description of the image to draw
    prompt: String,

    /// Name or path of the goose executable
    #[arg(long, default_value = "goose")]
    goose_command: String,

    /// Maximum time to wait for the agent, in seconds
    #[arg(long, default_value_t = 900)]
    timeout_secs: u64,
}

impl Cli {
    async fn run(self) -> Result<()> {
        let working_directory = std::env::current_dir()?;
        let generator = SvgGenerator::new(working_directory, Duration::from_secs(self.timeout_secs));
        let request = DrawRequest {
            output_path: self.path,
            prompt: self.prompt,
        };
        generator.draw_with_goose(&self.goose_command, &request).await
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    match Cli::parse().run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => {
            error!("{failure}");
            ExitCode::FAILURE
        }
    }
}
