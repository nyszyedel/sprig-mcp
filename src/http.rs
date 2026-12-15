use std::{net::SocketAddr, sync::Arc};

use anyhow::Result;
use axum::Router;
use rmcp::transport::streamable_http_server::{
    StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
};
use tokio::net::TcpListener;

use crate::server::Sprig;

pub async fn serve(sprig: Sprig, addr: SocketAddr, allowed_hosts: Vec<String>) -> Result<()> {
    let listener = TcpListener::bind(addr).await?;
    axum::serve(listener, router(sprig, allowed_hosts)).await?;
    Ok(())
}

fn router(sprig: Sprig, allowed_hosts: Vec<String>) -> Router {
    let mut config = StreamableHttpServerConfig::default();
    config.allowed_hosts.extend(allowed_hosts);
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
        let router = router(Sprig::new(vec![app], false), allowed_hosts);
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
