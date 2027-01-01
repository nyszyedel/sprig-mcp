use std::{collections::BTreeSet, time::Duration};

use anyhow::{Result, bail};
use serde_json::Value;

use crate::server::App;

/// MCP clients wait for the first answer of the server, so an application gets little time.
const STARTUP_LIMIT: Duration = Duration::from_secs(3);

/// Tools with the endpoints they read, one of them is enough, and what an application needs to have them.
const TOOLS: [(&str, &[&str], &str); 36] = [
    ("health", &["health"], ""),
    ("info", &["info"], ""),
    ("mappings", &["mappings"], ""),
    ("beans", &["beans"], ""),
    ("config", &["env"], ""),
    ("conditions", &["conditions"], ""),
    ("metrics", &["metrics", "prometheus"], ""),
    ("slow_endpoints", &["metrics", "prometheus"], ""),
    ("memory", &["metrics", "prometheus"], ""),
    (
        "changes",
        &["info", "mappings", "env", "sbom", "securityfilterchains"],
        "",
    ),
    ("connection_pools", &["metrics", "prometheus"], ""),
    ("thread_pools", &["metrics", "prometheus"], ""),
    ("loggers", &["loggers"], ""),
    ("thread_dump", &["threaddump"], ""),
    ("profile", &["threaddump"], ""),
    ("explain_request", &["mappings"], ""),
    ("scheduled_tasks", &["scheduledtasks"], ""),
    ("caches", &["caches"], "a CacheManager"),
    ("quartz_jobs", &["quartz"], "Quartz"),
    (
        "kafka_consumers",
        &["metrics", "prometheus"],
        "spring-kafka",
    ),
    ("modules", &["modulith"], "spring-modulith-actuator"),
    (
        "sessions",
        &["sessions"],
        "Spring Session with a repository that finds sessions by user",
    ),
    (
        "integration_flows",
        &["integrationgraph"],
        "Spring Integration",
    ),
    ("circuit_breakers", &["circuitbreakers"], "Resilience4j"),
    (
        "gateway_routes",
        &["gateway"],
        "Spring Cloud Gateway and management.endpoint.gateway.access=read-only",
    ),
    (
        "migrations",
        &["flyway", "liquibase"],
        "Flyway or Liquibase",
    ),
    (
        "http_exchanges",
        &["httpexchanges"],
        "an HttpExchangeRepository bean",
    ),
    (
        "audit_events",
        &["auditevents"],
        "an AuditEventRepository bean",
    ),
    (
        "logfile",
        &["logfile"],
        "logging.file.name or logging.file.path",
    ),
    (
        "exceptions",
        &["logfile"],
        "logging.file.name or logging.file.path",
    ),
    (
        "startup",
        &["startup"],
        "a BufferingApplicationStartup on the SpringApplication",
    ),
    (
        "dependencies",
        &["sbom"],
        "an SBOM from the CycloneDX build plugin",
    ),
    (
        "vulnerabilities",
        &["sbom"],
        "an SBOM from the CycloneDX build plugin, and sprig-mcp --osv",
    ),
    (
        "security",
        &["securityfilterchains"],
        "the library spring-security-inspector",
    ),
    (
        "simulate_request",
        &["securityfilterchains"],
        "the library spring-security-inspector",
    ),
    (
        "heap_histogram",
        &["heapdump"],
        "management.endpoint.heapdump.access=unrestricted, and sprig-mcp --allow-heap-dump",
    ),
];

/// Prints which tools work for each application, to try the configuration without an MCP client.
pub async fn run(apps: &[App]) -> Result<()> {
    let mut failed = 0;
    for app in apps {
        println!("{} ({})", app.name, app.url);
        match app.actuator.index().await {
            Ok(index) => println!("{}\n", report(&endpoints(&index))),
            Err(error) => {
                failed += 1;
                println!("  {error:#}\n");
            }
        }
    }
    if failed > 0 {
        bail!(
            "{failed} of {} applications cannot be inspected",
            apps.len()
        );
    }
    Ok(())
}

/// Tools that none of the applications can answer. Empty if one of them is not running yet, because it may have everything.
pub async fn unusable_tools(apps: &[App]) -> Vec<&'static str> {
    let mut exposed = BTreeSet::new();
    for app in apps {
        match tokio::time::timeout(STARTUP_LIMIT, app.actuator.index()).await {
            Ok(Ok(index)) => exposed.extend(endpoints(&index).into_iter().map(str::to_owned)),
            _ => return Vec::new(),
        }
    }
    TOOLS
        .iter()
        .filter(|(_, endpoints, _)| !endpoints.iter().any(|id| exposed.contains(*id)))
        .map(|(name, _, _)| *name)
        .collect()
}

/// Ids of the exposed endpoints, taken from links like metrics and metrics-requiredMetricName.
fn endpoints(index: &Value) -> BTreeSet<&str> {
    index["_links"]
        .as_object()
        .into_iter()
        .flat_map(|links| links.keys())
        .filter_map(|link| link.split('-').next())
        .collect()
}

fn report(exposed: &BTreeSet<&str>) -> String {
    let (working, missing): (Vec<_>, Vec<_>) = TOOLS
        .iter()
        .partition(|(_, endpoints, _)| endpoints.iter().any(|id| exposed.contains(id)));
    let names: Vec<&str> = working.iter().map(|(name, _, _)| *name).collect();
    let mut lines = vec![format!(
        "  {} of {} tools work: {}",
        working.len(),
        TOOLS.len(),
        names.join(", ")
    )];
    let ids: BTreeSet<&str> = missing
        .iter()
        .flat_map(|(_, endpoints, _)| endpoints.iter().copied())
        .collect();
    if !ids.is_empty() {
        lines.push(format!(
            "  To get the others, add to management.endpoints.web.exposure.include: {}",
            ids.into_iter().collect::<Vec<_>>().join(",")
        ));
    }
    lines.extend(
        missing
            .iter()
            .filter(|(_, _, needs)| !needs.is_empty())
            .map(|(name, _, needs)| format!("  {name} also needs {needs}")),
    );
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use wiremock::{Mock, MockServer, ResponseTemplate, matchers::path};

    use super::*;
    use crate::actuator::{Actuator, Auth};

    fn app(url: &str) -> App {
        App {
            name: url.to_owned(),
            url: url.to_owned(),
            actuator: Actuator::new(url, Auth::None).unwrap(),
        }
    }

    async fn exposing(endpoint: &str) -> MockServer {
        let server = MockServer::start().await;
        Mock::given(path("/actuator"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({ "_links": { endpoint: {} } })),
            )
            .mount(&server)
            .await;
        server
    }

    #[tokio::test]
    async fn finds_tools_that_no_application_can_answer() {
        let (first, second) = tokio::join!(exposing("quartz"), exposing("caches"));
        let [first, second] = [first, second].map(|server| format!("{}/actuator", server.uri()));
        let unusable = unusable_tools(&[app(&first)]).await;
        assert_eq!(unusable.len(), TOOLS.len() - 1);
        assert!(!unusable.contains(&"quartz_jobs"));
        let unusable = unusable_tools(&[app(&first), app(&second)]).await;
        assert!(!unusable.contains(&"quartz_jobs") && !unusable.contains(&"caches"));
    }

    #[tokio::test]
    async fn keeps_all_tools_while_an_application_is_down() {
        let app = app("http://127.0.0.1:9/actuator");
        assert_eq!(unusable_tools(&[app]).await, [""; 0]);
    }

    #[test]
    fn reports_missing_endpoints_and_what_they_need() {
        let exposed = TOOLS
            .iter()
            .flat_map(|(_, endpoints, _)| endpoints.iter().copied())
            .filter(|id| !["beans", "flyway", "liquibase"].contains(id))
            .collect();
        let report = report(&exposed);
        assert!(report.starts_with("  34 of 36 tools work: health, info, mappings, config,"));
        assert!(report.ends_with(
            "\n  To get the others, add to management.endpoints.web.exposure.include: beans,flyway,liquibase\n  \
             migrations also needs Flyway or Liquibase"
        ));
    }

    #[test]
    fn reads_endpoint_ids_from_the_index() {
        let index = json!({ "_links": { "self": {}, "metrics": {}, "metrics-requiredMetricName": {}, "env-toMatch": {} } });
        assert_eq!(
            endpoints(&index),
            BTreeSet::from(["self", "metrics", "env"])
        );
    }
}
