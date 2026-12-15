use std::{net::SocketAddr, sync::Arc};

use anyhow::Result;
use axum::Router;
use rmcp::transport::streamable_http_server::{
    StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
};
use tokio::net::TcpListener;

use crate::server::Sprig;

pub async fn serve(sprig: Sprig, addr: SocketAddr) -> Result<()> {
    let listener = TcpListener::bind(addr).await?;
    axum::serve(listener, router(sprig)).await?;
    Ok(())
}

fn router(sprig: Sprig) -> Router {
    let service = StreamableHttpService::new(
        move || Ok(sprig.clone()),
        Arc::new(LocalSessionManager::default()),
        StreamableHttpServerConfig::default(),
    );
    Router::new().route_service("/mcp", service)
}
