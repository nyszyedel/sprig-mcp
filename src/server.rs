use rmcp::{
    ServerHandler,
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::{Implementation, ServerCapabilities, ServerConfig},
    tool, tool_handler, tool_router,
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;

use crate::{actuator::Actuator, beans, conditions, config, mappings};

#[derive(Debug, Deserialize, JsonSchema)]
pub struct MappingsRequest {
    /// Text that must appear in the HTTP method, path or handler, e.g. "/orders" or "OrderController". Without it, all mappings except Actuator's own are listed.
    filter: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct BeansRequest {
    /// Part of the bean name or class name, e.g. "OrderService" or "DataSource".
    query: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ConditionsRequest {
    /// Part of the auto-configuration class or bean method name, e.g. "DataSource" or "Jackson".
    query: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ConfigRequest {
    /// Full property name or part of it, e.g. "server.port" or "datasource".
    query: String,
}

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
        self.fetch("health", pretty).await
    }

    #[tool(
        description = "HTTP endpoints of the application: method, path and the controller method that handles it."
    )]
    async fn mappings(
        &self,
        Parameters(request): Parameters<MappingsRequest>,
    ) -> Result<String, String> {
        self.fetch("mappings", |value| {
            mappings::summarize(value, request.filter.as_deref())
        })
        .await
    }

    #[tool(
        description = "Spring beans whose name or class contains the query, with their scope, the beans they depend on and the beans that use them."
    )]
    async fn beans(&self, Parameters(request): Parameters<BeansRequest>) -> Result<String, String> {
        self.fetch("beans", |value| beans::summarize(value, &request.query))
            .await
    }

    #[tool(
        description = "Configuration properties whose name contains the query: the effective value, the property source it comes from and the definitions it overrides."
    )]
    async fn config(
        &self,
        Parameters(request): Parameters<ConfigRequest>,
    ) -> Result<String, String> {
        self.fetch("env", |value| config::summarize(value, &request.query))
            .await
    }

    #[tool(
        description = "Explains why auto-configurations and their bean methods are active or not: every condition that passed or failed, e.g. a missing class, bean or property."
    )]
    async fn conditions(
        &self,
        Parameters(request): Parameters<ConditionsRequest>,
    ) -> Result<String, String> {
        self.fetch("conditions", |value| {
            conditions::summarize(value, &request.query)
        })
        .await
    }

    async fn fetch(
        &self,
        endpoint: &str,
        summarize: impl FnOnce(&Value) -> String,
    ) -> Result<String, String> {
        self.actuator
            .get(endpoint)
            .await
            .map(|value| summarize(&value))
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
