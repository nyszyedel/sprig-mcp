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

use crate::{
    actuator::{Actuator, Auth},
    server::Sprig,
};

/// MCP server that lets AI agents inspect a running Spring Boot application.
#[derive(Debug, Parser)]
#[command(version)]
struct Args {
    /// Base URL of the Actuator endpoints.
    #[arg(long, default_value = "http://localhost:8080/actuator")]
    url: String,

    /// User name for HTTP basic authentication.
    #[arg(
        long,
        env = "SPRIG_USERNAME",
        hide_env_values = true,
        requires = "password"
    )]
    username: Option<String>,

    /// Password for HTTP basic authentication.
    #[arg(
        long,
        env = "SPRIG_PASSWORD",
        hide_env_values = true,
        requires = "username"
    )]
    password: Option<String>,

    /// Bearer token, e.g. a JWT.
    #[arg(
        long,
        env = "SPRIG_TOKEN",
        hide_env_values = true,
        conflicts_with = "username"
    )]
    token: Option<String>,
}

impl Args {
    fn auth(self) -> Auth {
        match (self.username, self.password, self.token) {
            (Some(username), Some(password), _) => Auth::Basic { username, password },
            (_, _, Some(token)) => Auth::Bearer(token),
            _ => Auth::None,
        }
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();
    let url = args.url.clone();
    let service = Sprig::new(Actuator::new(&url, args.auth())?)
        .serve(stdio())
        .await?;
    service.waiting().await?;
    Ok(())
}
