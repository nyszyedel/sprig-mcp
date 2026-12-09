use rmcp::{
    ServerHandler,
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::{Implementation, ServerCapabilities, ServerConfig},
    tool, tool_handler, tool_router,
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;

use crate::{actuator::Actuator, beans, conditions, config, loggers, mappings, metrics, security};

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
pub struct SimulateRequest {
    /// Request path without context path, e.g. "/api/admin/users".
    path: String,
    /// HTTP method, GET if absent.
    method: Option<String>,
    /// Roles of the simulated user, e.g. ["USER", "ADMIN"]. ROLE_ is added if missing. Anonymous user if roles and authorities are absent.
    roles: Option<Vec<String>>,
    /// Authorities used as they are, e.g. ["SCOPE_read"].
    authorities: Option<Vec<String>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct MetricsRequest {
    /// Exact metric name to get its values, e.g. "jvm.memory.used". Any other text lists the metric names that contain it, no name lists all.
    name: Option<String>,
    /// Tags to narrow an exact metric down, each as "name:value", e.g. ["area:heap"].
    tags: Option<Vec<String>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct LoggersRequest {
    /// Part of the logger or logger group name, e.g. "org.springframework.security" or "web".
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

    #[tool(
        description = "Spring Security setup: filter chains in the order they are tried with their authorization rules, chains that are never reached because an earlier chain matches first, and methods secured by annotations, including annotations that are silently not checked. Needs spring-security-inspector in the application."
    )]
    async fn security(&self) -> Result<String, String> {
        self.fetch("securityfilterchains", security::summarize)
            .await
            .map_err(inspector_hint)
    }

    #[tool(
        description = "Simulates a request against Spring Security without sending it: which filter chain handles it and whether access is granted for the given roles or an anonymous user. Needs spring-security-inspector in the application."
    )]
    async fn simulate_request(
        &self,
        Parameters(request): Parameters<SimulateRequest>,
    ) -> Result<String, String> {
        let path: Vec<&str> = request
            .path
            .split('/')
            .filter(|segment| !segment.is_empty())
            .collect();
        let roles = request.roles.unwrap_or_default().join(",");
        let authorities = request.authorities.unwrap_or_default().join(",");
        let method = request.method.unwrap_or_else(|| "GET".to_owned());
        let query = [
            ("method", method.as_str()),
            ("roles", roles.as_str()),
            ("authorities", authorities.as_str()),
        ];
        self.actuator
            .get_with("securityfilterchains", &path, &query)
            .await
            .map(|value| security::simulation(&value))
            .map_err(|error| inspector_hint(format!("{error:#}")))
    }

    #[tool(
        description = "Micrometer metrics: lists metric names, or the current values and available tags of one metric, e.g. jvm.memory.used or http.server.requests."
    )]
    async fn metrics(
        &self,
        Parameters(request): Parameters<MetricsRequest>,
    ) -> Result<String, String> {
        let list = self
            .actuator
            .get("metrics")
            .await
            .map_err(|error| format!("{error:#}"))?;
        let name = request.name.as_deref();
        let Some(name) = name.filter(|name| metrics::names(&list).contains(name)) else {
            return Ok(metrics::matching_names(&list, name));
        };
        let tags = request.tags.unwrap_or_default();
        let query: Vec<(&str, &str)> = tags.iter().map(|tag| ("tag", tag.as_str())).collect();
        self.actuator
            .get_with("metrics", &[name], &query)
            .await
            .map(|value| metrics::detail(&value))
            .map_err(|error| {
                let error = format!("{error:#}");
                if tags.is_empty() || !error.contains("404") {
                    error
                } else {
                    format!("{name} has no measurements for the tags {tags:?}. Call it without tags to see the available tag values.")
                }
            })
    }

    #[tool(
        description = "Log levels of loggers and logger groups whose name contains the query: the effective level and whether it is configured or inherited."
    )]
    async fn loggers(
        &self,
        Parameters(request): Parameters<LoggersRequest>,
    ) -> Result<String, String> {
        self.fetch("loggers", |value| loggers::summarize(value, &request.query))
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

fn inspector_hint(error: String) -> String {
    if error.contains("404") {
        format!(
            "{error} The endpoint comes from spring-security-inspector, add it to the application: https://github.com/nyszyedel/spring-security-inspector"
        )
    } else {
        error
    }
}

fn pretty(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string())
}
