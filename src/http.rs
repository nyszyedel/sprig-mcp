use std::{net::SocketAddr, sync::Arc};

use anyhow::{Context, Result};
use axum::{
    Router,
    extract::{Request, State},
    http::{StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::get,
};
use rmcp::transport::streamable_http_server::{
    StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
};
use tokio::net::TcpListener;

use crate::server::Sprig;

pub async fn serve(
    sprig: Sprig,
    addr: SocketAddr,
    allowed_hosts: Vec<String>,
    token: Option<String>,
) -> Result<()> {
    let listener = TcpListener::bind(addr)
        .await
        .with_context(|| format!("could not listen on {addr}"))?;
    eprintln!(
        "sprig-mcp listening on http://{}/mcp",
        listener.local_addr()?
    );
    if token.is_none() && !addr.ip().is_loopback() {
        eprintln!(
            "warning: anyone who can reach port {} can use the tools, set --http-token to require a token",
            addr.port()
        );
    }
    let config = config(allowed_hosts);
    let sessions = config.cancellation_token.clone();
    axum::serve(listener, router(sprig, config, token))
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

fn router(sprig: Sprig, config: StreamableHttpServerConfig, token: Option<String>) -> Router {
    let service = StreamableHttpService::new(
        move || Ok(sprig.clone()),
        Arc::new(LocalSessionManager::default()),
        config,
    );
    let router = Router::new().route_service("/mcp", service);
    let router = match token {
        Some(token) => router.route_layer(middleware::from_fn_with_state(
            Arc::<str>::from(token),
            require_token,
        )),
        None => router,
    };
    router.route("/healthz", get(|| async { "ok" }))
}

async fn require_token(State(token): State<Arc<str>>, request: Request, next: Next) -> Response {
    let sent = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|value| value.as_bytes().strip_prefix(b"Bearer "));
    if sent.is_some_and(|sent| same(sent, token.as_bytes())) {
        next.run(request).await
    } else {
        (
            StatusCode::UNAUTHORIZED,
            [(header::WWW_AUTHENTICATE, "Bearer")],
        )
            .into_response()
    }
}

/// Compares in constant time, so response times do not reveal the token.
fn same(left: &[u8], right: &[u8]) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .fold(0, |difference, (a, b)| difference | (a ^ b))
            == 0
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::{
        actuator::{Actuator, Auth},
        server::{App, Permissions},
    };

    async fn start() -> String {
        start_with(vec![], None).await
    }

    async fn start_with(allowed_hosts: Vec<String>, token: Option<String>) -> String {
        let url = "http://localhost:8080/actuator".to_owned();
        let app = App {
            name: "orders".to_owned(),
            actuator: Actuator::new(&url, Auth::None).unwrap(),
            url,
        };
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let router = router(
            Sprig::new(vec![app], Permissions::default()),
            config(allowed_hosts),
            token,
        );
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
        let url = start_with(vec!["sprig".to_owned()], None).await;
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

    #[tokio::test]
    async fn answers_only_requests_with_the_token() {
        let url = start_with(vec![], Some("secret".to_owned())).await;
        for (authorization, expected) in [
            (None, 401),
            (Some("Bearer wrong!"), 401),
            (Some("Bearer secret2"), 401),
            (Some("Basic secret"), 401),
            (Some("Bearer secret"), 200),
        ] {
            let mut request = reqwest::Client::new()
                .post(&url)
                .header("Accept", "application/json, text/event-stream")
                .json(&initialize());
            if let Some(authorization) = authorization {
                request = request.header("Authorization", authorization);
            }
            let status = request.send().await.unwrap().status();
            assert_eq!(status.as_u16(), expected, "{authorization:?}");
        }
    }

    #[tokio::test]
    async fn answers_health_checks_without_the_token() {
        let url = start_with(vec![], Some("secret".to_owned())).await;
        let response = reqwest::get(url.replace("/mcp", "/healthz")).await.unwrap();
        assert_eq!(response.text().await.unwrap(), "ok");
    }
}
