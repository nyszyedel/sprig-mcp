use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use rmcp::{
    ServerHandler,
    handler::server::{
        router::{prompt::PromptRouter, tool::ToolRouter},
        wrapper::Parameters,
    },
    model::{Implementation, ServerCapabilities, ServerConfig, ToolAnnotations},
    prompt_handler, tool, tool_handler, tool_router,
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;

use crate::{
    actuator::Actuator, auditevents, beans, breakers, caches, conditions, config, configprops,
    dependencies, diagnosis, exceptions, gateway, health, heap, httpexchanges, info, integration,
    kafka, logfile, loggers, mappings, memory, metrics, migrations, modules, osv, osv::Osv, pools,
    profile, quartz, request, scheduledtasks, security, sessions, snapshot::Snapshot, startup,
    threaddump, threads, traffic,
};

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AppRequest {
    /// Name of the application to inspect. Only needed when several are configured, see the server instructions.
    app: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct MappingsRequest {
    /// Text that must appear in the HTTP method, path or handler, e.g. "/orders" or "OrderController". Without it, all mappings except Actuator's own are listed.
    filter: Option<String>,
    /// Name of the application to inspect. Only needed when several are configured, see the server instructions.
    app: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct BeansRequest {
    /// Part of the bean name or class name, e.g. "OrderService" or "DataSource".
    query: String,
    /// Name of the application to inspect. Only needed when several are configured, see the server instructions.
    app: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ConditionsRequest {
    /// Part of the auto-configuration class or bean method name, e.g. "DataSource" or "Jackson".
    query: String,
    /// Name of the application to inspect. Only needed when several are configured, see the server instructions.
    app: Option<String>,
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
    /// Origin of a web page that sends the request with JavaScript, e.g. `https://shop.example.com`. Checks CORS as well.
    origin: Option<String>,
    /// Headers that this page sets, e.g. ["Authorization", "Content-Type"].
    headers: Option<Vec<String>>,
    /// Name of the application to inspect. Only needed when several are configured, see the server instructions.
    app: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct MetricsRequest {
    /// Exact metric name to get its values, e.g. "jvm.memory.used". Any other text lists the metric names that contain it, no name lists all.
    name: Option<String>,
    /// Tags to narrow an exact metric down, each as "name:value", e.g. ["area:heap"].
    tags: Option<Vec<String>>,
    /// Watch an exact metric for this many seconds, at most 20, to see how much it changes, e.g. requests per second.
    seconds: Option<u64>,
    /// Name of the application to inspect. Only needed when several are configured, see the server instructions.
    app: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct LoggersRequest {
    /// Part of the logger or logger group name, e.g. "org.springframework.security" or "web".
    query: String,
    /// Name of the application to inspect. Only needed when several are configured, see the server instructions.
    app: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct LogfileRequest {
    /// Text that must appear in the line, ignoring case, e.g. "ERROR" or "OrderService". Only the last 256 KB of the log are searched.
    filter: Option<String>,
    /// Number of lines from the end of the log, 100 if absent, at most 500.
    lines: Option<usize>,
    /// Name of the application to inspect. Only needed when several are configured, see the server instructions.
    app: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ExceptionsRequest {
    /// Part of the exception, message, logged line or stack frame, ignoring case, e.g. "OrderService" or "Timeout".
    query: Option<String>,
    /// Name of the application to inspect. Only needed when several are configured, see the server instructions.
    app: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct StartupRequest {
    /// Part of the bean or step name, e.g. "dataSource" or "spring.data". Without it, all steps are compared.
    query: Option<String>,
    /// Name of the application to inspect. Only needed when several are configured, see the server instructions.
    app: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SetLogLevelRequest {
    /// Full logger or logger group name, e.g. "org.springframework.security" or "ROOT".
    logger: String,
    /// New level: TRACE, DEBUG, INFO, WARN, ERROR or OFF. Without it, the configured level is removed and the logger inherits its parent's level again.
    level: Option<String>,
    /// Name of the application to change. Only needed when several are configured, see the server instructions.
    app: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ScheduledTasksRequest {
    /// Part of the scheduled method, e.g. "ReportJob" or "cleanup". Without it, all scheduled tasks are listed.
    query: Option<String>,
    /// Name of the application to inspect. Only needed when several are configured, see the server instructions.
    app: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct QuartzJobsRequest {
    /// Part of the job's name, group or class, e.g. "report". Without it, all jobs are listed.
    query: Option<String>,
    /// Name of the application to inspect. Only needed when several are configured, see the server instructions.
    app: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GatewayRoutesRequest {
    /// Path of a request, e.g. "/api/orders/7", to see which route takes it. Without it, all routes are listed.
    path: Option<String>,
    /// HTTP method of the request, GET by default.
    method: Option<String>,
    /// Name of the application to inspect. Only needed when several are configured, see the server instructions.
    app: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CircuitBreakersRequest {
    /// Part of the name, e.g. "payment". Without it, all circuit breakers are listed.
    query: Option<String>,
    /// Name of the application to inspect. Only needed when several are configured, see the server instructions.
    app: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct KafkaConsumersRequest {
    /// Part of the topic name, e.g. "orders". Without it, all topics are listed.
    query: Option<String>,
    /// Name of the application to inspect. Only needed when several are configured, see the server instructions.
    app: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ModulesRequest {
    /// Part of the name or package of a module, e.g. "order". Without it, all modules are listed.
    query: Option<String>,
    /// Name of the application to inspect. Only needed when several are configured, see the server instructions.
    app: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SessionsRequest {
    /// Exact name of the user, e.g. "alice".
    username: String,
    /// Name of the application to inspect. Only needed when several are configured, see the server instructions.
    app: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct IntegrationFlowsRequest {
    /// Part of the name of an endpoint or channel, e.g. "orders". Without it, all endpoints are listed.
    query: Option<String>,
    /// Name of the application to inspect. Only needed when several are configured, see the server instructions.
    app: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CachesRequest {
    /// Part of the cache name, e.g. "customers". Without it, all caches are listed.
    query: Option<String>,
    /// Name of the application to inspect. Only needed when several are configured, see the server instructions.
    app: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct EvictCacheRequest {
    /// Exact name of the cache to clear, e.g. "customers".
    cache: String,
    /// Cache manager of the cache. Only needed when several cache managers have a cache with this name.
    cache_manager: Option<String>,
    /// Name of the application to change. Only needed when several are configured, see the server instructions.
    app: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AuditEventsRequest {
    /// Part of the user name, event type, exception or address, ignoring case, e.g. "bob" or "FAILURE". Without it, all events are listed.
    query: Option<String>,
    /// Name of the application to inspect. Only needed when several are configured, see the server instructions.
    app: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct HttpExchangesRequest {
    /// Text that must appear in the request line, e.g. "/orders", "POST" or "-> 500". Without it, the latest requests are listed.
    filter: Option<String>,
    /// Only requests that failed with a status of 400 or higher.
    failed_only: Option<bool>,
    /// Name of the application to inspect. Only needed when several are configured, see the server instructions.
    app: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ConfigRequest {
    /// Full property name or part of it, e.g. "server.port" or "datasource".
    query: String,
    /// Name of the application to inspect. Only needed when several are configured, see the server instructions.
    app: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DependenciesRequest {
    /// Part of the group, name or version of a library, e.g. "jackson-databind" or "org.apache.tomcat".
    query: String,
    /// Name of the application to inspect. Only needed when several are configured, see the server instructions.
    app: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct HeapHistogramRequest {
    /// Part of the class name, e.g. "com.example" or "Order[]". Without it, the largest classes are listed.
    query: Option<String>,
    /// Name of the application to inspect. Only needed when several are configured, see the server instructions.
    app: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CompareConfigRequest {
    /// Name of the application to compare with, see the server instructions.
    other: String,
    /// Part of the property name, e.g. "datasource". Without it, all properties are compared.
    query: Option<String>,
    /// Name of the first application, the default one if absent.
    app: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ProfileRequest {
    /// How long to watch, 5 seconds if absent, at most 20.
    seconds: Option<u64>,
    /// Name of the application, the default one if absent.
    app: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SlowEndpointsRequest {
    /// Part of the path, e.g. "orders". Without it, all endpoints except the Actuator are shown.
    query: Option<String>,
    /// true for the requests the application sends to other services instead of those it receives.
    outgoing: Option<bool>,
    /// Count only the requests of the next seconds instead of all since the start, at most 20. To see what is slow or fails now.
    seconds: Option<u64>,
    /// Name of the application, the default one if absent.
    app: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CompareDependenciesRequest {
    /// Name of the application to compare with, see the server instructions.
    other: String,
    /// Part of the library name, e.g. "jackson". Without it, all libraries are compared.
    query: Option<String>,
    /// Name of the first application, the default one if absent.
    app: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CompareMappingsRequest {
    /// Name of the application to compare with, see the server instructions.
    other: String,
    /// Name of the first application, the default one if absent.
    app: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ChangesRequest {
    /// true to forget the remembered state and remember the current one instead.
    restart: Option<bool>,
    /// Name of the application to inspect. Only needed when several are configured, see the server instructions.
    app: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CompareSecurityRequest {
    /// Name of the application to compare with, see the server instructions.
    other: String,
    /// Name of the first application, the default one if absent.
    app: Option<String>,
}

/// Longest time to watch the application, clients give up on tools that take much longer.
const MAX_WATCH: u64 = 20;

#[derive(Debug, Clone)]
pub struct App {
    pub name: String,
    pub url: String,
    pub actuator: Actuator,
}

#[derive(Debug, Clone)]
pub struct Sprig {
    apps: Vec<App>,
    tool_router: ToolRouter<Self>,
    prompt_router: PromptRouter<Self>,
    /// The latest heap histogram of each application.
    heaps: Arc<Mutex<HashMap<String, heap::Snapshot>>>,
    /// The first state of each application that `changes` saw.
    snapshots: Arc<Mutex<HashMap<String, Snapshot>>>,
    osv: Osv,
    /// Tools left out because the applications do not expose what they need.
    hidden: Vec<&'static str>,
}

/// What the tools may do besides reading.
#[derive(Debug, Default, Clone, Copy)]
pub struct Permissions {
    pub writes: bool,
    pub heap_dump: bool,
    pub osv: bool,
}

#[tool_router]
impl Sprig {
    pub fn new(apps: Vec<App>, permissions: Permissions) -> Self {
        let mut tool_router = Self::tool_router();
        let mut prompt_router = Self::prompt_router();
        for (name, route) in &mut tool_router.map {
            let changes = WRITE_TOOLS.contains(&name.as_ref());
            route.attr.annotations = Some(
                ToolAnnotations::new()
                    .read_only(!changes)
                    .destructive(name == "evict_cache")
                    .idempotent(true)
                    .open_world(name == "vulnerabilities"),
            );
        }
        if !permissions.writes {
            for tool in WRITE_TOOLS {
                tool_router.remove_route(tool);
            }
        }
        if !permissions.heap_dump {
            tool_router.remove_route("heap_histogram");
            prompt_router.remove_route("memory_leak");
        }
        if !permissions.osv {
            tool_router.remove_route("vulnerabilities");
        }
        if apps.len() < 2 {
            tool_router.remove_route("compare_config");
            tool_router.remove_route("compare_mappings");
            tool_router.remove_route("compare_dependencies");
            tool_router.remove_route("compare_security");
        }
        Self {
            apps,
            tool_router,
            prompt_router,
            heaps: Arc::default(),
            snapshots: Arc::default(),
            osv: Osv::new(osv::URL),
            hidden: Vec::new(),
        }
    }

    /// Leaves out tools the applications cannot answer, so they do not fill the context of the agent.
    pub fn without(mut self, tools: Vec<&'static str>) -> Self {
        self.hidden = tools
            .into_iter()
            .filter(|tool| self.tool_router.has_route(tool))
            .collect();
        for tool in &self.hidden {
            self.tool_router.remove_route(tool);
        }
        self
    }

    #[tool(
        description = "Looks for problems in the whole application at once: components that are down, deadlocks, failing requests and scheduled tasks, pending migrations, unreachable security chains, a full heap, busy request threads, waiting async tasks, exhausted database connections, too many open files, certificates that expire, settings that lose or leak data and logged errors. A good first step when something is wrong but it is not clear where."
    )]
    async fn diagnose(
        &self,
        Parameters(request): Parameters<AppRequest>,
    ) -> Result<String, String> {
        diagnosis::run(self.actuator(request.app.as_deref())?)
            .await
            .map(|report| report.to_string())
    }

    #[tool(
        description = "Health of the Spring Boot application and each of its components (database, disk space, ...)."
    )]
    async fn health(&self, Parameters(request): Parameters<AppRequest>) -> Result<String, String> {
        self.fetch(request.app, "health", health::summarize).await
    }

    #[tool(
        description = "Which version of the application runs: build version and time, Git commit, Java and operating system, as far as the application provides them."
    )]
    async fn info(&self, Parameters(request): Parameters<AppRequest>) -> Result<String, String> {
        self.fetch(request.app, "info", info::summarize).await
    }

    #[tool(
        description = "HTTP endpoints of the application: method, path and the controller method that handles it."
    )]
    async fn mappings(
        &self,
        Parameters(request): Parameters<MappingsRequest>,
    ) -> Result<String, String> {
        self.fetch(request.app.clone(), "mappings", |value| {
            mappings::summarize(value, request.filter.as_deref())
        })
        .await
    }

    #[tool(
        description = "Spring beans whose name or class contains the query, with their scope, the beans they depend on and the beans that use them."
    )]
    async fn beans(&self, Parameters(request): Parameters<BeansRequest>) -> Result<String, String> {
        self.fetch(request.app.clone(), "beans", |value| {
            beans::summarize(value, &request.query)
        })
        .await
    }

    #[tool(
        description = "Configuration properties whose name contains the query: the effective value, the property source it comes from and the definitions it overrides. For properties that are not set, the default the application uses."
    )]
    async fn config(
        &self,
        Parameters(request): Parameters<ConfigRequest>,
    ) -> Result<String, String> {
        let actuator = self.actuator(request.app.as_deref())?;
        let env = actuator
            .get("env")
            .await
            .map_err(|error| format!("{error:#}"))?;
        if let Some(summary) = config::summarize(&env, &request.query) {
            return Ok(summary);
        }
        let not_set = format!("No property name contains '{}'.", request.query);
        let defaults = actuator
            .get("configprops")
            .await
            .map(|configprops| configprops::summarize(&configprops, &request.query));
        Ok(match defaults {
            Ok(Some(defaults)) => {
                format!("No property source sets it, the application uses:\n{defaults}")
            }
            Ok(None) => not_set,
            Err(_) => format!("{not_set} Expose the 'configprops' endpoint to see default values."),
        })
    }

    #[tool(
        description = "Configuration properties that have different effective values in two of the configured applications, e.g. staging and production. System properties and environment variables count only where they override another property."
    )]
    async fn compare_config(
        &self,
        Parameters(request): Parameters<CompareConfigRequest>,
    ) -> Result<String, String> {
        let (left, right) = self.pair(request.app.as_deref(), &request.other)?;
        let (left_env, right_env) =
            tokio::try_join!(left.actuator.get("env"), right.actuator.get("env"))
                .map_err(|error| format!("{error:#}"))?;
        Ok(config::compare(
            (&left.name, &left_env),
            (&right.name, &right_env),
            request.query.as_deref().unwrap_or_default(),
        ))
    }

    #[tool(
        description = "Explains why auto-configurations and their bean methods are active or not: every condition that passed or failed, e.g. a missing class, bean or property."
    )]
    async fn conditions(
        &self,
        Parameters(request): Parameters<ConditionsRequest>,
    ) -> Result<String, String> {
        self.fetch(request.app.clone(), "conditions", |value| {
            conditions::summarize(value, &request.query)
        })
        .await
    }

    #[tool(
        description = "Spring Security setup: filter chains in the order they are tried with their authorization rules, chains that are never reached because an earlier chain matches first, methods secured by annotations, including annotations that are silently not checked, and the endpoints an anonymous user can call. Needs spring-security-inspector in the application."
    )]
    async fn security(
        &self,
        Parameters(request): Parameters<AppRequest>,
    ) -> Result<String, String> {
        self.fetch(request.app, "securityfilterchains", security::summarize)
            .await
            .map_err(inspector_hint)
    }

    #[tool(
        description = "What changed in the running application: version, endpoints, security rules, configuration and libraries. The first call remembers the state, later calls compare with it. Call it before you change code or configuration and again after the restart, to check that exactly the intended things changed."
    )]
    async fn changes(
        &self,
        Parameters(request): Parameters<ChangesRequest>,
    ) -> Result<String, String> {
        let app = select(&self.apps, request.app.as_deref())?;
        let current = Snapshot::take(&app.actuator)
            .await
            .map_err(|error| format!("{error:#}"))?;
        let mut snapshots = self
            .snapshots
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match snapshots.get(&app.name) {
            Some(before) if !request.restart.unwrap_or_default() => Ok(before.changes(&current)),
            _ => {
                snapshots.insert(app.name.clone(), current);
                Ok(
                    "Remembered the current state. Call this tool again after the change."
                        .to_owned(),
                )
            }
        }
    }

    #[tool(
        description = "HTTP endpoints that only one of two configured applications has, e.g. staging and production, to see what a release adds or removes."
    )]
    async fn compare_mappings(
        &self,
        Parameters(request): Parameters<CompareMappingsRequest>,
    ) -> Result<String, String> {
        let (left, right) = self.pair(request.app.as_deref(), &request.other)?;
        let (left_mappings, right_mappings) = tokio::try_join!(
            left.actuator.get("mappings"),
            right.actuator.get("mappings")
        )
        .map_err(|error| format!("{error:#}"))?;
        Ok(mappings::compare(
            (&left.name, &left_mappings),
            (&right.name, &right_mappings),
        ))
    }

    #[tool(
        description = "Compares who may call which endpoint in two configured applications, e.g. staging and production: endpoints only one of them leaves open, different rules and endpoints only one of them has. Needs spring-security-inspector 1.0 in both applications."
    )]
    async fn compare_security(
        &self,
        Parameters(request): Parameters<CompareSecurityRequest>,
    ) -> Result<String, String> {
        let (left, right) = self.pair(request.app.as_deref(), &request.other)?;
        let (left_report, right_report) = tokio::try_join!(
            left.actuator.get("securityfilterchains"),
            right.actuator.get("securityfilterchains")
        )
        .map_err(|error| inspector_hint(format!("{error:#}")))?;
        security::compare((&left.name, &left_report), (&right.name, &right_report))
    }

    #[tool(
        description = "Simulates a request against Spring Security without sending it: which filter chain handles it and whether access is granted for the given roles or an anonymous user. With an origin it also tells whether CORS blocks the request and why. Needs spring-security-inspector in the application."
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
        let headers = request.headers.unwrap_or_default().join(",");
        let origin = request.origin.unwrap_or_default();
        let query = [
            ("method", method.as_str()),
            ("roles", roles.as_str()),
            ("authorities", authorities.as_str()),
            ("origin", origin.as_str()),
            ("headers", headers.as_str()),
        ];
        self.actuator(request.app.as_deref())?
            .get_with("securityfilterchains", &path, &query)
            .await
            .map(|value| security::simulation(&value) + &security::cors(&value, &origin))
            .map_err(|error| inspector_hint(format!("{error:#}")))
    }

    #[tool(
        description = "Explains what happens to a request without sending it: which controller method handles it or why none does (404, 405), which security filter chain applies and whether access is granted, whether a CSRF token is needed, whether CORS blocks it if an origin is given, and how such requests went so far, with the exceptions of the controller method if the log file is exposed. A good first step for a request that fails."
    )]
    async fn explain_request(
        &self,
        Parameters(request): Parameters<SimulateRequest>,
    ) -> Result<String, String> {
        let method = request.method.unwrap_or_else(|| "GET".to_owned());
        let request_to_explain = request::Request {
            method: &method.to_uppercase(),
            path: &request.path,
            roles: &request.roles.unwrap_or_default().join(","),
            authorities: &request.authorities.unwrap_or_default().join(","),
            origin: &request.origin.unwrap_or_default(),
            headers: &request.headers.unwrap_or_default().join(","),
        };
        request::explain(self.actuator(request.app.as_deref())?, &request_to_explain).await
    }

    #[tool(
        description = "Micrometer metrics: lists metric names, or the current values and available tags of one metric, e.g. jvm.memory.used or http.server.requests."
    )]
    async fn metrics(
        &self,
        Parameters(request): Parameters<MetricsRequest>,
    ) -> Result<String, String> {
        let actuator = self.actuator(request.app.as_deref())?;
        let list = actuator
            .get("metrics")
            .await
            .map_err(|error| format!("{error:#}"))?;
        let name = request.name.as_deref();
        let Some(name) = name.filter(|name| metrics::names(&list).contains(name)) else {
            return Ok(metrics::matching_names(&list, name));
        };
        let tags = request.tags.unwrap_or_default();
        let query: Vec<(&str, &str)> = tags.iter().map(|tag| ("tag", tag.as_str())).collect();
        let first = actuator
            .get_with("metrics", &[name], &query)
            .await
            .map_err(|error| {
                let error = format!("{error:#}");
                if tags.is_empty() || !error.contains("returned 404") {
                    error
                } else {
                    format!("{name} has no measurements for the tags {tags:?}. Call it without tags to see the available tag values.")
                }
            })?;
        let Some(seconds) = request.seconds else {
            return Ok(metrics::detail(&first));
        };
        let start = Instant::now();
        tokio::time::sleep(Duration::from_secs(seconds.clamp(1, MAX_WATCH))).await;
        let second = actuator
            .get_with("metrics", &[name], &query)
            .await
            .map_err(|error| format!("{error:#}"))?;
        Ok(metrics::change(&first, &second, start.elapsed()))
    }

    #[tool(
        description = "Which endpoints are slow or fail: number of requests since the start, mean and maximum duration, share of the total time and server errors by endpoint. With outgoing, the same for requests to other services, to see whether one of them slows the application down. With seconds, only the traffic of that time."
    )]
    async fn slow_endpoints(
        &self,
        Parameters(request): Parameters<SlowEndpointsRequest>,
    ) -> Result<String, String> {
        let metric = if request.outgoing.unwrap_or_default() {
            "http.client.requests"
        } else {
            "http.server.requests"
        };
        let actuator = self.actuator(request.app.as_deref())?;
        let query = request.query.as_deref();
        match request.seconds {
            Some(seconds) => {
                let time = Duration::from_secs(seconds.clamp(1, MAX_WATCH));
                traffic::watch(actuator, metric, query, time).await
            }
            None => traffic::report(actuator, metric, query).await,
        }
        .map_err(|error| format!("{error:#}"))
    }

    #[tool(
        description = "Database connection pools (HikariCP): connections in use and idle, threads that wait for one, timeouts and how long connections are held. For errors like 'Connection is not available, request timed out'."
    )]
    async fn connection_pools(
        &self,
        Parameters(request): Parameters<AppRequest>,
    ) -> Result<String, String> {
        pools::report(self.actuator(request.app.as_deref())?).await
    }

    #[tool(
        description = "Thread pools: busy threads of the web server (Tomcat, Jetty) and of each executor behind @Async and @Scheduled, tasks that wait in their queues and why a pool does not grow. For tasks that start late or 'TaskRejectedException'."
    )]
    async fn thread_pools(
        &self,
        Parameters(request): Parameters<AppRequest>,
    ) -> Result<String, String> {
        threads::report(self.actuator(request.app.as_deref())?).await
    }

    #[tool(
        description = "Memory of the JVM: how full the heap and its areas are, memory outside the heap, and how often and how long the garbage collector pauses the application. For which classes fill the heap, see heap_histogram if it is offered."
    )]
    async fn memory(&self, Parameters(request): Parameters<AppRequest>) -> Result<String, String> {
        memory::report(self.actuator(request.app.as_deref())?).await
    }

    #[tool(
        description = "Kafka topics the application consumes: how many records its consumers are behind, how fast they read and how long they need to catch up. For events that arrive late or not at all."
    )]
    async fn kafka_consumers(
        &self,
        Parameters(request): Parameters<KafkaConsumersRequest>,
    ) -> Result<String, String> {
        kafka::report(
            self.actuator(request.app.as_deref())?,
            request.query.as_deref(),
        )
        .await
    }

    #[tool(
        description = "Modules of a Spring Modulith application: which other modules each one uses, through beans, types or events, and which ones use it. Shows what a change to a module affects. Needs spring-modulith-actuator in the application."
    )]
    async fn modules(
        &self,
        Parameters(request): Parameters<ModulesRequest>,
    ) -> Result<String, String> {
        self.fetch(request.app.clone(), "modulith", |value| {
            modules::summarize(value, request.query.as_deref())
        })
        .await
        .map_err(modulith_hint)
    }

    #[tool(
        description = "Sessions of one user in an application with Spring Session: when each was created and last used, when it ends and which attributes it holds. For users who are logged out unexpectedly or stay logged in. Session ids are left out."
    )]
    async fn sessions(
        &self,
        Parameters(request): Parameters<SessionsRequest>,
    ) -> Result<String, String> {
        self.actuator(request.app.as_deref())?
            .get_with("sessions", &[], &[("username", &request.username)])
            .await
            .map(|value| sessions::summarize(&value, &request.username))
            .map_err(|error| sessions_hint(format!("{error:#}")))
    }

    #[tool(
        description = "Flows of Spring Integration: every endpoint with the channels it reads from and writes to, and how many messages it handled or failed. For messages that get lost between two steps. Needs spring-integration-core and @EnableIntegrationManagement for the numbers."
    )]
    async fn integration_flows(
        &self,
        Parameters(request): Parameters<IntegrationFlowsRequest>,
    ) -> Result<String, String> {
        self.fetch(request.app.clone(), "integrationgraph", |value| {
            integration::summarize(value, request.query.as_deref())
        })
        .await
    }

    #[tool(
        description = "Changes the log level of a logger or logger group in the running application, e.g. to DEBUG while investigating a problem. Takes effect immediately and lasts until the application restarts."
    )]
    async fn set_log_level(
        &self,
        Parameters(request): Parameters<SetLogLevelRequest>,
    ) -> Result<String, String> {
        let level = match request.level.as_deref().map(str::to_uppercase) {
            Some(level) if !LEVELS.contains(&level.as_str()) => {
                return Err(format!(
                    "Unknown level '{level}'. Use one of {}.",
                    LEVELS.join(", ")
                ));
            }
            level => level,
        };
        let actuator = self.actuator(request.app.as_deref())?;
        actuator
            .post(
                "loggers",
                &[&request.logger],
                &serde_json::json!({ "configuredLevel": level }),
            )
            .await
            .map_err(|error| format!("{error:#}"))?;
        let current = actuator
            .get_with("loggers", &[&request.logger], &[])
            .await
            .map_err(|error| format!("{error:#}"))?;
        Ok(loggers::changed(&request.logger, &current))
    }

    #[tool(
        description = "Log levels of loggers and logger groups whose name contains the query: the effective level and whether it is configured or inherited."
    )]
    async fn loggers(
        &self,
        Parameters(request): Parameters<LoggersRequest>,
    ) -> Result<String, String> {
        self.fetch(request.app.clone(), "loggers", |value| {
            loggers::summarize(value, &request.query)
        })
        .await
    }

    #[tool(
        description = "Scheduled methods (@Scheduled and other scheduled tasks) and when they run: cron expression, fixed delay, fixed rate or custom trigger, the next run and whether the last run failed."
    )]
    async fn scheduled_tasks(
        &self,
        Parameters(request): Parameters<ScheduledTasksRequest>,
    ) -> Result<String, String> {
        self.fetch(request.app.clone(), "scheduledtasks", |value| {
            scheduledtasks::summarize(value, request.query.as_deref())
        })
        .await
    }

    #[tool(
        description = "Quartz jobs with their triggers: cron expression or interval, next and last run and whether a trigger is paused or failed. For @Scheduled methods use scheduled_tasks."
    )]
    async fn quartz_jobs(
        &self,
        Parameters(request): Parameters<QuartzJobsRequest>,
    ) -> Result<String, String> {
        quartz::jobs(
            self.actuator(request.app.as_deref())?,
            request.query.as_deref(),
        )
        .await
    }

    #[tool(
        description = "Routes of a Spring Cloud Gateway in the order it tries them, with predicates, filters and target, and routes that are never used because an earlier one takes their requests. With a path it tells which route takes the request and which address it goes to. Needs Spring Cloud Gateway in the application."
    )]
    async fn gateway_routes(
        &self,
        Parameters(request): Parameters<GatewayRoutesRequest>,
    ) -> Result<String, String> {
        let method = request.method.unwrap_or_else(|| "GET".to_owned());
        gateway::describe(
            self.actuator(request.app.as_deref())?,
            &method.to_uppercase(),
            request.path.as_deref(),
        )
        .await
    }

    #[tool(
        description = "Circuit breakers of Resilience4j: which ones are open and reject every call, since when, how many of the last calls failed and the last error. Use it when calls to another service fail at once with CallNotPermittedException, or a fallback answers all the time. The health endpoint may still say UP. Needs Resilience4j in the application."
    )]
    async fn circuit_breakers(
        &self,
        Parameters(request): Parameters<CircuitBreakersRequest>,
    ) -> Result<String, String> {
        breakers::describe(
            self.actuator(request.app.as_deref())?,
            request.query.as_deref(),
        )
        .await
    }

    #[tool(
        description = "Caches of the application grouped by cache manager, with the store behind each cache. Shows how often a read found a value, if the cache records statistics, to see whether it is worth it."
    )]
    async fn caches(
        &self,
        Parameters(request): Parameters<CachesRequest>,
    ) -> Result<String, String> {
        let actuator = self.actuator(request.app.as_deref())?;
        caches::list(actuator, request.query.as_deref()).await
    }

    #[tool(
        description = "Recent HTTP requests the application handled, newest first: time, method, path, response status and duration, to find failing or slow calls. Needs an HttpExchangeRepository bean in the application."
    )]
    async fn http_exchanges(
        &self,
        Parameters(request): Parameters<HttpExchangesRequest>,
    ) -> Result<String, String> {
        self.fetch(request.app.clone(), "httpexchanges", |value| {
            httpexchanges::summarize(
                value,
                request.filter.as_deref(),
                request.failed_only.unwrap_or_default(),
            )
        })
        .await
        .map_err(repository_hint)
    }

    #[tool(
        description = "Logins and denied requests that Spring Security reported, counted by user: failed logins with the reason, successful logins, access denied, with the time of the last one and the addresses. Helps when a user cannot log in or is denied access. Requests rejected because of a missing CSRF token are not recorded. Needs an AuditEventRepository bean in the application."
    )]
    async fn audit_events(
        &self,
        Parameters(request): Parameters<AuditEventsRequest>,
    ) -> Result<String, String> {
        self.fetch(request.app.clone(), "auditevents", |value| {
            auditevents::summarize(value, request.query.as_deref())
        })
        .await
        .map_err(audit_hint)
    }

    #[tool(
        description = "Database migrations managed by Flyway or Liquibase: the current schema version, applied and pending Flyway migrations or applied Liquibase change sets."
    )]
    async fn migrations(
        &self,
        Parameters(request): Parameters<AppRequest>,
    ) -> Result<String, String> {
        let flyway = self
            .fetch(request.app.clone(), "flyway", migrations::flyway)
            .await;
        match flyway {
            Err(error) if error.contains("returned 404") => self
                .fetch(request.app, "liquibase", migrations::liquibase)
                .await
                .map_err(|error| {
                    if error.contains("returned 404") {
                        "Neither /flyway nor /liquibase is available. The application uses neither, or the endpoints are not exposed (management.endpoints.web.exposure.include).".to_owned()
                    } else {
                        error
                    }
                }),
            result => result,
        }
    }

    #[tool(
        description = "Last lines of the application's log file, e.g. to find the stack trace of a failed request. Needs logging.file.name or logging.file.path in the application."
    )]
    async fn logfile(
        &self,
        Parameters(request): Parameters<LogfileRequest>,
    ) -> Result<String, String> {
        self.actuator(request.app.as_deref())?
            .tail("logfile", LOG_BYTES)
            .await
            .map(|log| logfile::summarize(&log, request.filter.as_deref(), request.lines))
            .map_err(|error| logfile_hint(format!("{error:#}")))
    }

    #[tool(
        description = "Exceptions in the application's log, counted by root cause and by the place in the code of the application that threw them, separated into those since its last start and older ones. Better than logfile to find out which errors occur. Reads the last 2 MB of the log, plain text or JSON. Needs logging.file.name or logging.file.path in the application."
    )]
    async fn exceptions(
        &self,
        Parameters(request): Parameters<ExceptionsRequest>,
    ) -> Result<String, String> {
        self.actuator(request.app.as_deref())?
            .tail("logfile", exceptions::LOG_BYTES)
            .await
            .map(|log| exceptions::summarize(&log, request.query.as_deref()))
            .map_err(|error| logfile_hint(format!("{error:#}")))
    }

    #[tool(
        description = "Slowest steps of the application start, e.g. which beans take long to create. Needs a BufferingApplicationStartup in the application."
    )]
    async fn startup(
        &self,
        Parameters(request): Parameters<StartupRequest>,
    ) -> Result<String, String> {
        self.fetch(request.app.clone(), "startup", |value| {
            startup::summarize(value, request.query.as_deref())
        })
        .await
        .map_err(startup_hint)
    }

    #[tool(
        description = "Libraries the running application contains whose group, name or version contains the query, with the exact version and the dependency that brings them in, e.g. to check whether it is affected by a vulnerability. Needs an SBOM in the application."
    )]
    async fn dependencies(
        &self,
        Parameters(request): Parameters<DependenciesRequest>,
    ) -> Result<String, String> {
        self.actuator(request.app.as_deref())?
            .get_with("sbom", &["application"], &[])
            .await
            .map(|sbom| dependencies::summarize(&sbom, &request.query))
            .map_err(|error| sbom_hint(format!("{error:#}")))
    }

    #[tool(
        description = "Compares the library versions of two configured applications, e.g. staging and production: different versions and libraries only one of them has. Needs an SBOM in both applications."
    )]
    async fn compare_dependencies(
        &self,
        Parameters(request): Parameters<CompareDependenciesRequest>,
    ) -> Result<String, String> {
        let (left, right) = self.pair(request.app.as_deref(), &request.other)?;
        let (left_sbom, right_sbom) = tokio::try_join!(
            left.actuator.get_with("sbom", &["application"], &[]),
            right.actuator.get_with("sbom", &["application"], &[])
        )
        .map_err(|error| sbom_hint(format!("{error:#}")))?;
        Ok(dependencies::compare(
            (&left.name, &left_sbom),
            (&right.name, &right_sbom),
            request.query.as_deref().unwrap_or_default(),
        ))
    }

    #[tool(
        description = "Known vulnerabilities (CVEs) of the libraries the running application contains, the most severe first, with the version that fixes them and the dependency that brings the library in. Asks osv.dev. Needs an SBOM in the application."
    )]
    async fn vulnerabilities(
        &self,
        Parameters(request): Parameters<AppRequest>,
    ) -> Result<String, String> {
        let sbom = self
            .actuator(request.app.as_deref())?
            .get_with("sbom", &["application"], &[])
            .await
            .map_err(|error| sbom_hint(format!("{error:#}")))?;
        self.osv
            .report(&dependencies::published(&sbom))
            .await
            .map_err(|error| format!("{error:#}"))
    }

    #[tool(
        description = "Thread dump of the running application, for when it hangs or is slow: deadlocks, blocked and waiting threads grouped by the lock they wait for, the thread holding it and where in the code each thread waits."
    )]
    async fn thread_dump(
        &self,
        Parameters(request): Parameters<AppRequest>,
    ) -> Result<String, String> {
        self.fetch(request.app, "threaddump", threaddump::summarize)
            .await
    }

    #[tool(
        description = "Where the application spends its time right now: takes thread dumps for some seconds and counts in which methods of the application the threads run or wait, e.g. to find what uses the CPU or which query is slow. Call it while the slow work happens. Virtual threads are not included."
    )]
    async fn profile(
        &self,
        Parameters(request): Parameters<ProfileRequest>,
    ) -> Result<String, String> {
        let seconds = request.seconds.unwrap_or(5).clamp(1, MAX_WATCH);
        profile::run(
            self.actuator(request.app.as_deref())?,
            Duration::from_secs(seconds),
        )
        .await
        .map_err(|error| format!("{error:#}"))
    }

    #[tool(
        description = "Which classes use the memory: number and size of the reachable objects per class. Later calls also show what grew since the last one, to find a memory leak. The application pauses while it writes the heap dump, from a second to minutes for a large heap, so ask before using it in production. Object contents are not read."
    )]
    async fn heap_histogram(
        &self,
        Parameters(request): Parameters<HeapHistogramRequest>,
    ) -> Result<String, String> {
        let app = select(&self.apps, request.app.as_deref())?;
        let histogram = heap::load(&app.actuator)
            .await
            .map_err(|error| heap_dump_hint(format!("{error:#}")))?;
        let mut heaps = self
            .heaps
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let summary = heap::summarize(&histogram, request.query.as_deref(), heaps.get(&app.name));
        let snapshot = heap::Snapshot {
            taken: Instant::now(),
            histogram,
        };
        heaps.insert(app.name.clone(), snapshot);
        Ok(summary)
    }

    #[tool(
        description = "Removes all entries from one cache in the running application, e.g. to check whether a stale cache causes a wrong result."
    )]
    async fn evict_cache(
        &self,
        Parameters(request): Parameters<EvictCacheRequest>,
    ) -> Result<String, String> {
        let actuator = self.actuator(request.app.as_deref())?;
        let all = actuator
            .get("caches")
            .await
            .map_err(|error| format!("{error:#}"))?;
        let managers = caches::managers_of(&all, &request.cache);
        let manager = match (request.cache_manager.as_deref(), managers.as_slice()) {
            (_, []) => return Err(format!("No cache is named '{}'.", request.cache)),
            (Some(manager), _) if !managers.contains(&manager) => {
                return Err(format!(
                    "Cache manager '{manager}' has no cache '{}'. It is in: {}.",
                    request.cache,
                    managers.join(", ")
                ));
            }
            (Some(manager), _) => manager,
            (None, [manager]) => manager,
            (None, _) => {
                return Err(format!(
                    "Several cache managers have a cache '{}': {}. Pass one as cache_manager.",
                    request.cache,
                    managers.join(", ")
                ));
            }
        };
        actuator
            .delete("caches", &[&request.cache], &[("cacheManager", manager)])
            .await
            .map_err(|error| format!("{error:#}"))?;
        Ok(format!("Cleared cache {} of {manager}.", request.cache))
    }

    #[tool(
        description = "Makes the running application read its configuration again, e.g. from a Spring Cloud Config server, and tells which properties changed. Needs Spring Cloud and the refresh endpoint."
    )]
    async fn refresh_config(
        &self,
        Parameters(request): Parameters<AppRequest>,
    ) -> Result<String, String> {
        self.actuator(request.app.as_deref())?
            .trigger("refresh")
            .await
            .map(|changed| config::refreshed(&changed))
            .map_err(|error| format!("{error:#}"))
    }

    /// Two different applications to compare.
    fn pair(&self, app: Option<&str>, other: &str) -> Result<(&App, &App), String> {
        let left = select(&self.apps, app)?;
        let right = select(&self.apps, Some(other))?;
        if left.name == right.name {
            return Err(format!("Pass an application other than '{}'.", left.name));
        }
        Ok((left, right))
    }

    async fn fetch(
        &self,
        app: Option<String>,
        endpoint: &str,
        summarize: impl FnOnce(&Value) -> String,
    ) -> Result<String, String> {
        self.actuator(app.as_deref())?
            .get(endpoint)
            .await
            .map(|value| summarize(&value))
            .map_err(|error| format!("{error:#}"))
    }
}

impl Sprig {
    fn actuator(&self, name: Option<&str>) -> Result<&Actuator, String> {
        select(&self.apps, name).map(|app| &app.actuator)
    }
}

#[tool_handler(router = self.tool_router)]
#[prompt_handler(router = self.prompt_router)]
impl ServerHandler for Sprig {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_prompts()
                .build(),
        )
        .with_server_info(Implementation::new(
            env!("CARGO_PKG_NAME"),
            env!("CARGO_PKG_VERSION"),
        ))
        .with_instructions(format!(
            "{}{}",
            instructions(&self.apps),
            left_out(&self.hidden)
        ))
    }
}

const LOG_BYTES: usize = 256 * 1024;

/// Tools that change the running application.
const WRITE_TOOLS: [&str; 3] = ["set_log_level", "evict_cache", "refresh_config"];

const LEVELS: [&str; 6] = ["TRACE", "DEBUG", "INFO", "WARN", "ERROR", "OFF"];

fn select<'a>(apps: &'a [App], name: Option<&str>) -> Result<&'a App, String> {
    let Some(name) = name else {
        return apps
            .first()
            .ok_or_else(|| "No application configured.".to_owned());
    };
    apps.iter().find(|app| app.name == name).ok_or_else(|| {
        format!(
            "Unknown app '{name}'. Known apps: {}.",
            names(apps).join(", ")
        )
    })
}

fn instructions(apps: &[App]) -> String {
    match apps {
        [app] => format!(
            "Inspects the running Spring Boot application at {} through its Actuator endpoints.",
            app.url
        ),
        _ => {
            let listed: Vec<String> = apps
                .iter()
                .map(|app| format!("{} ({})", app.name, app.url))
                .collect();
            format!(
                "Inspects these running Spring Boot applications through their Actuator endpoints: {}. Pass the name as `app` to every tool; without it, {} is used.",
                listed.join(", "),
                names(apps)[0]
            )
        }
    }
}

/// Lets the agent explain why a tool is missing instead of guessing.
fn left_out(tools: &[&str]) -> String {
    if tools.is_empty() {
        return String::new();
    }
    format!(
        " Tools left out, because the application does not expose their endpoints: {}. `sprig-mcp --check` tells what they need, restart sprig-mcp afterwards.",
        tools.join(", ")
    )
}

fn names(apps: &[App]) -> Vec<&str> {
    apps.iter().map(|app| app.name.as_str()).collect()
}

fn inspector_hint(error: String) -> String {
    if error.contains("returned 404") {
        format!(
            "{error} The endpoint comes from spring-security-inspector, add it to the application: https://github.com/nyszyedel/spring-security-inspector"
        )
    } else {
        error
    }
}

fn modulith_hint(error: String) -> String {
    if error.contains("returned 404") {
        format!("{error} The endpoint comes from spring-modulith-actuator.")
    } else {
        error
    }
}

fn sessions_hint(error: String) -> String {
    if error.contains("returned 404") {
        format!(
            "{error} The endpoint only exists with Spring Session and a repository that finds sessions by user, e.g. Redis with spring.session.redis.repository-type=indexed or JDBC."
        )
    } else {
        error
    }
}

fn repository_hint(error: String) -> String {
    if error.contains("returned 404") {
        format!(
            "{error} The endpoint only exists when the application has an HttpExchangeRepository bean, e.g. new InMemoryHttpExchangeRepository()."
        )
    } else {
        error
    }
}

fn audit_hint(error: String) -> String {
    if error.contains("returned 404") {
        format!(
            "{error} The endpoint only exists when the application has an AuditEventRepository bean, e.g. new InMemoryAuditEventRepository()."
        )
    } else {
        error
    }
}

fn logfile_hint(error: String) -> String {
    if error.contains("returned 404") {
        format!(
            "{error} The endpoint only exists when the application writes a log file, set logging.file.name or logging.file.path."
        )
    } else {
        error
    }
}

fn startup_hint(error: String) -> String {
    if error.contains("returned 404") {
        format!(
            "{error} The endpoint only exists when the application records its start: call setApplicationStartup(new BufferingApplicationStartup(2048)) on the SpringApplication before run()."
        )
    } else {
        error
    }
}

fn heap_dump_hint(error: String) -> String {
    if error.contains("returned 404") {
        format!(
            "{error} Spring Boot also disables the endpoint by default, set management.endpoint.heapdump.access=unrestricted."
        )
    } else {
        error
    }
}

fn sbom_hint(error: String) -> String {
    if error.contains("returned 404") {
        format!(
            "{error} The endpoint only exists when the build adds an SBOM to the application: apply the CycloneDX plugin for Maven or Gradle, Spring Boot configures it."
        )
    } else {
        error
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actuator::Auth;

    const ALL: Permissions = Permissions {
        writes: true,
        heap_dump: true,
        osv: true,
    };

    #[test]
    fn offers_write_tools_only_when_allowed() {
        for tool in WRITE_TOOLS {
            assert!(
                !Sprig::new(apps(), Permissions::default())
                    .tool_router
                    .has_route(tool)
            );
            assert!(Sprig::new(apps(), ALL).tool_router.has_route(tool));
        }
    }

    fn apps() -> Vec<App> {
        ["orders", "billing"]
            .iter()
            .enumerate()
            .map(|(index, name)| {
                let url = format!("http://localhost:{}/actuator", 8080 + index);
                App {
                    name: (*name).to_owned(),
                    actuator: Actuator::new(&url, Auth::None).unwrap(),
                    url,
                }
            })
            .collect()
    }

    async fn sprig_for(server: &wiremock::MockServer) -> Sprig {
        let url = format!("{}/actuator", server.uri());
        let app = App {
            name: "orders".to_owned(),
            actuator: Actuator::new(&url, Auth::None).unwrap(),
            url,
        };
        Sprig::new(vec![app], ALL)
    }

    #[tokio::test]
    async fn falls_back_to_liquibase_when_flyway_is_missing() {
        let server = wiremock::MockServer::start().await;
        wiremock::Mock::given(wiremock::matchers::path("/actuator/liquibase"))
            .respond_with(wiremock::ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "contexts": { "application": { "liquibaseBeans": { "liquibase": { "changeSets": [] } } } }
            })))
            .mount(&server)
            .await;
        let summary = sprig_for(&server)
            .await
            .migrations(Parameters(AppRequest { app: None }))
            .await
            .unwrap();
        assert_eq!(
            summary,
            "Liquibase liquibase (application): 0 change sets applied"
        );
    }

    #[tokio::test]
    async fn asks_for_the_cache_manager_of_an_ambiguous_cache() {
        let server = wiremock::MockServer::start().await;
        wiremock::Mock::given(wiremock::matchers::path("/actuator/caches"))
            .respond_with(
                wiremock::ResponseTemplate::new(200).set_body_json(serde_json::json!({
                    "cacheManagers": {
                        "cacheManager": { "caches": { "customers": {} } },
                        "redisCacheManager": { "caches": { "customers": {} } }
                    }
                })),
            )
            .mount(&server)
            .await;
        let request = EvictCacheRequest {
            cache: "customers".to_owned(),
            cache_manager: None,
            app: None,
        };
        let error = sprig_for(&server)
            .await
            .evict_cache(Parameters(request))
            .await
            .unwrap_err();
        assert_eq!(
            error,
            "Several cache managers have a cache 'customers': cacheManager, redisCacheManager. Pass one as cache_manager."
        );
    }

    #[test]
    fn selects_the_first_app_by_default_and_others_by_name() {
        let apps = apps();
        assert_eq!(select(&apps, None).unwrap().name, "orders");
        assert_eq!(select(&apps, Some("billing")).unwrap().name, "billing");
        assert_eq!(
            select(&apps, Some("shipping")).unwrap_err(),
            "Unknown app 'shipping'. Known apps: orders, billing."
        );
    }

    #[test]
    fn instructions_name_every_app() {
        let apps = apps();
        assert_eq!(
            instructions(&apps[..1]),
            "Inspects the running Spring Boot application at http://localhost:8080/actuator through its Actuator endpoints."
        );
        assert_eq!(
            instructions(&apps),
            "Inspects these running Spring Boot applications through their Actuator endpoints: orders (http://localhost:8080/actuator), billing (http://localhost:8081/actuator). Pass the name as `app` to every tool; without it, orders is used."
        );
    }

    #[tokio::test]
    async fn explains_how_to_get_a_log_file() {
        let server = wiremock::MockServer::start().await;
        let request = LogfileRequest {
            filter: None,
            lines: None,
            app: None,
        };
        let error = sprig_for(&server)
            .await
            .logfile(Parameters(request))
            .await
            .unwrap_err();
        assert!(error.contains("set logging.file.name or logging.file.path"));
    }

    #[tokio::test]
    async fn explains_how_to_record_the_start() {
        let server = wiremock::MockServer::start().await;
        let request = StartupRequest {
            query: None,
            app: None,
        };
        let error = sprig_for(&server)
            .await
            .startup(Parameters(request))
            .await
            .unwrap_err();
        assert!(error.contains("BufferingApplicationStartup"));
    }

    async fn config_answer(server: &wiremock::MockServer) -> String {
        wiremock::Mock::given(wiremock::matchers::path("/actuator/env"))
            .respond_with(
                wiremock::ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!({ "propertySources": [] })),
            )
            .mount(server)
            .await;
        let request = ConfigRequest {
            query: "server.shutdown".to_owned(),
            app: None,
        };
        sprig_for(server)
            .await
            .config(Parameters(request))
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn shows_the_default_of_a_property_that_is_not_set() {
        let server = wiremock::MockServer::start().await;
        wiremock::Mock::given(wiremock::matchers::path("/actuator/configprops"))
            .respond_with(wiremock::ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "contexts": { "application": { "beans": { "server": {
                    "prefix": "server", "properties": { "shutdown": "GRACEFUL" }, "inputs": { "shutdown": {} }
                } } } }
            })))
            .mount(&server)
            .await;
        assert_eq!(
            config_answer(&server).await,
            "No property source sets it, the application uses:\nserver.shutdown = GRACEFUL (default)"
        );
    }

    #[tokio::test]
    async fn answers_without_defaults_when_configprops_is_not_exposed() {
        let server = wiremock::MockServer::start().await;
        assert_eq!(
            config_answer(&server).await,
            "No property name contains 'server.shutdown'. Expose the 'configprops' endpoint to see default values."
        );
    }

    #[tokio::test]
    async fn explains_how_to_get_an_sbom() {
        let server = wiremock::MockServer::start().await;
        let request = DependenciesRequest {
            query: "log4j".to_owned(),
            app: None,
        };
        let error = sprig_for(&server)
            .await
            .dependencies(Parameters(request))
            .await
            .unwrap_err();
        assert!(error.contains("apply the CycloneDX plugin"));
    }

    #[test]
    fn offers_the_comparison_only_for_several_apps() {
        let one = apps().into_iter().take(1).collect();
        assert!(
            !Sprig::new(one, Permissions::default())
                .tool_router
                .has_route("compare_config")
        );
        assert!(
            Sprig::new(apps(), Permissions::default())
                .tool_router
                .has_route("compare_config")
        );
    }

    #[tokio::test]
    async fn does_not_compare_an_app_with_itself() {
        let request = CompareConfigRequest {
            other: "orders".to_owned(),
            query: None,
            app: None,
        };
        let error = Sprig::new(apps(), Permissions::default())
            .compare_config(Parameters(request))
            .await
            .unwrap_err();
        assert_eq!(error, "Pass an application other than 'orders'.");
    }

    #[test]
    fn tells_clients_which_tools_change_the_application() {
        let sprig = Sprig::new(apps(), ALL);
        for tool in sprig.tool_router.list_all() {
            let read_only = tool.annotations.unwrap().read_only_hint;
            let changes = WRITE_TOOLS.contains(&tool.name.as_ref());
            assert_eq!(read_only, Some(!changes), "{}", tool.name);
        }
    }

    #[test]
    fn offers_heap_histograms_only_when_allowed() {
        let sprig = Sprig::new(apps(), Permissions::default());
        assert!(!sprig.tool_router.has_route("heap_histogram"));
        assert!(!sprig.prompt_router.has_route("memory_leak"));
        assert!(
            Sprig::new(apps(), ALL)
                .tool_router
                .has_route("heap_histogram")
        );
    }

    #[test]
    fn leaves_out_tools_and_says_so() {
        let sprig =
            Sprig::new(apps(), Permissions::default()).without(vec!["caches", "heap_histogram"]);
        assert!(!sprig.tool_router.has_route("caches"));
        assert!(sprig.tool_router.has_route("health"));
        let instructions = sprig.get_info().instructions.unwrap();
        assert!(instructions.contains("expose their endpoints: caches. "));
    }

    #[tokio::test]
    async fn reads_the_configuration_again() {
        let server = wiremock::MockServer::start().await;
        wiremock::Mock::given(wiremock::matchers::method("POST"))
            .and(wiremock::matchers::path("/actuator/refresh"))
            .respond_with(
                wiremock::ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!(["pool.size"])),
            )
            .mount(&server)
            .await;
        let request = AppRequest { app: None };
        let answer = sprig_for(&server)
            .await
            .refresh_config(Parameters(request))
            .await;
        assert!(answer.unwrap().contains("1 property changed: pool.size"));
    }

    #[tokio::test]
    async fn compares_with_the_first_state_it_saw() {
        let server = wiremock::MockServer::start().await;
        let info = |version: &str| {
            let body = serde_json::json!({ "build": { "version": version } });
            wiremock::Mock::given(wiremock::matchers::path("/actuator/info"))
                .respond_with(wiremock::ResponseTemplate::new(200).set_body_json(body))
        };
        let sprig = sprig_for(&server).await;
        let changes = async |restart| {
            let request = ChangesRequest { restart, app: None };
            sprig.changes(Parameters(request)).await.unwrap()
        };
        info("1.0").up_to_n_times(1).mount(&server).await;
        info("1.1").mount(&server).await;
        assert!(changes(None).await.starts_with("Remembered"));
        for _ in 0..2 {
            assert!(changes(None).await.contains("+ build.version: 1.1"));
        }
        assert!(changes(Some(true)).await.starts_with("Remembered"));
        assert!(changes(None).await.starts_with("Nothing changed"));
    }

    #[tokio::test]
    async fn remembers_the_last_heap_histogram() {
        let server = wiremock::MockServer::start().await;
        wiremock::Mock::given(wiremock::matchers::path("/actuator/heapdump"))
            .respond_with(
                wiremock::ResponseTemplate::new(200).set_body_bytes(crate::hprof::tests::dump()),
            )
            .mount(&server)
            .await;
        let sprig = sprig_for(&server).await;
        let histogram = async || {
            let request = HeapHistogramRequest {
                query: None,
                app: None,
            };
            sprig.heap_histogram(Parameters(request)).await.unwrap()
        };
        assert!(!histogram().await.contains("since the last call"));
        assert!(histogram().await.contains("since the last call"));
    }

    #[tokio::test]
    async fn looks_up_vulnerabilities_only_when_allowed() {
        assert!(
            !Sprig::new(apps(), Permissions::default())
                .tool_router
                .has_route("vulnerabilities")
        );
        let server = wiremock::MockServer::start().await;
        wiremock::Mock::given(wiremock::matchers::path("/actuator/sbom/application"))
            .respond_with(wiremock::ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "components": [{ "group": "org.example", "name": "log", "version": "2.0", "purl": "pkg:maven/org.example/log@2.0" }]
            })))
            .mount(&server)
            .await;
        let database = crate::osv::tests::database().await;
        let mut sprig = sprig_for(&server).await;
        sprig.osv = Osv::new(&database.uri());
        let report = sprig
            .vulnerabilities(Parameters(AppRequest { app: None }))
            .await
            .unwrap();
        assert!(report.contains("CRITICAL CVE-2026-1 in org.example:log 2.0"));
    }
}
