use rmcp::{
    ServerHandler,
    handler::server::router::tool::ToolRouter,
    model::{Implementation, ServerCapabilities, ServerConfig},
    tool, tool_handler, tool_router,
};
use serde_json::Value;

use crate::actuator::Actuator;

#[derive(Debug, Clone)]
pub struct Sprig {
    actuator: Actuator,
    tool_router: ToolRouter<Self>,
}

#[tool_router]
impl Sprig {
    pub fn new(actuator: Actuator) -> Self {
        Self {
            actuator,
            tool_router: Self::tool_router(),
        }
    }

    #[tool(
        description = "Health of the Spring Boot application and each of its components (database, disk space, ...)."
    )]
    async fn health(&self) -> Result<String, String> {
        self.fetch("health").await
    }

    async fn fetch(&self, endpoint: &str) -> Result<String, String> {
        self.actuator
            .get(endpoint)
            .await
            .map(|value| pretty(&value))
            .map_err(|error| format!("{error:#}"))
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for Sprig {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(
                env!("CARGO_PKG_NAME"),
                env!("CARGO_PKG_VERSION"),
            ))
            .with_instructions(
                "Inspects a running Spring Boot application through its Actuator endpoints.",
            )
    }
}

fn pretty(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string())
}
