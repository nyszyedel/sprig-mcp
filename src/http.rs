use std::{net::SocketAddr, sync::Arc};

use anyhow::{Context, Result};
use axum::Router;
use rmcp::transport::streamable_http_server::{
    StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
};
use tokio::net::TcpListener;

use crate::server::Sprig;

pub async fn serve(sprig: Sprig, addr: SocketAddr, allowed_hosts: Vec<String>) -> Result<()> {
    let listener = TcpListener::bind(addr)
        .await
        .with_context(|| format!("could not listen on {addr}"))?;
    eprintln!(
        "sprig-mcp listening on http://{}/mcp",
        listener.local_addr()?
    );
    if !addr.ip().is_loopback() {
        eprintln!(
            "warning: the MCP endpoint has no authentication, anyone who can reach port {} can use the tools",
            addr.port()
        );
    }
    let config = config(allowed_hosts);
    let sessions = config.cancellation_token.clone();
    axum::serve(listener, router(sprig, config))
        .with_graceful_shutdown(async move {
            shutdown_signal().await;
            sessions.cancel();
        })
        .await?;
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = tokio::signal::ctrl_c();
    #[cfg(unix)]
    {
        let mut terminate =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                .expect("SIGTERM handler");
        tokio::select! {
            _ = ctrl_c => {}
            _ = terminate.recv() => {}
        }
    }
    #[cfg(not(unix))]
    let _ = ctrl_c.await;
}

fn config(allowed_hosts: Vec<String>) -> StreamableHttpServerConfig {
    let mut config = StreamableHttpServerConfig::default();
    config.allowed_hosts.extend(allowed_hosts);
    config
}

fn router(sprig: Sprig, config: StreamableHttpServerConfig) -> Router {
    let service = StreamableHttpService::new(
        move || Ok(sprig.clone()),
        Arc::new(LocalSessionManager::default()),
        config,
    );
    Router::new().route_service("/mcp", service)
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::{
        actuator::{Actuator, Auth},
        server::App,
    };

    async fn start() -> String {
        start_with(vec![]).await
    }

    async fn start_with(allowed_hosts: Vec<String>) -> String {
        let url = "http://localhost:8080/actuator".to_owned();
        let app = App {
            name: "orders".to_owned(),
            actuator: Actuator::new(&url, Auth::None).unwrap(),
            url,
        };
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let router = router(Sprig::new(vec![app], false), config(allowed_hosts));
        tokio::spawn(async move { axum::serve(listener, router).await });
        format!("http://{addr}/mcp")
    }

    fn initialize() -> Value {
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "test", "version": "1" }
            }
        })
    }

    #[tokio::test]
    async fn answers_initialize_over_http() {
        let url = start().await;
        let body = reqwest::Client::new()
            .post(&url)
            .header("Accept", "application/json, text/event-stream")
            .json(&initialize())
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        let message: Value = body
            .lines()
            .filter_map(|line| line.strip_prefix("data: "))
            .find_map(|data| serde_json::from_str(data).ok())
            .unwrap();
        assert_eq!(message["result"]["serverInfo"]["name"], "sprig-mcp");
    }

    #[tokio::test]
    async fn rejects_requests_for_other_hosts() {
        let url = start().await;
        let status = reqwest::Client::new()
            .post(&url)
            .header("Host", "attacker.example")
            .header("Accept", "application/json, text/event-stream")
            .json(&initialize())
            .send()
            .await
            .unwrap()
            .status();
        assert_eq!(status, reqwest::StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn accepts_requests_for_allowed_hosts() {
        let url = start_with(vec!["sprig".to_owned()]).await;
        let status = reqwest::Client::new()
            .post(&url)
            .header("Host", "sprig:3000")
            .header("Accept", "application/json, text/event-stream")
            .json(&initialize())
            .send()
            .await
            .unwrap()
            .status();
        assert_eq!(status, reqwest::StatusCode::OK);
    }
}
