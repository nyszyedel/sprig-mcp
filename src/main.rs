mod actuator;
mod beans;
mod conditions;
mod config;
mod loggers;
mod mappings;
mod metrics;
mod security;
mod server;

use anyhow::Result;
use clap::Parser;
use rmcp::{ServiceExt, transport::stdio};

use crate::{actuator::Actuator, server::Sprig};

/// MCP server that lets AI agents inspect a running Spring Boot application.
#[derive(Debug, Parser)]
#[command(version)]
struct Args {
    /// Base URL of the Actuator endpoints.
    #[arg(long, default_value = "http://localhost:8080/actuator")]
    url: String,
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();
    let service = Sprig::new(Actuator::new(&args.url)?).serve(stdio()).await?;
    service.waiting().await?;
    Ok(())
}
