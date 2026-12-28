use std::cmp::Ordering;

use serde_json::Value;

use crate::{actuator::Actuator, exceptions, gateway, mappings, security};

pub struct Request<'a> {
    pub method: &'a str,
    pub path: &'a str,
    pub roles: &'a str,
    pub authorities: &'a str,
    pub origin: &'a str,
    pub headers: &'a str,
}

/// Follows a request through the application: the controller method, Spring Security and how it went so far.
pub async fn explain(actuator: &Actuator, request: &Request<'_>) -> Result<String, String> {
    let path = request.path.split('?').next().unwrap_or_default();
    let segments = segments(path);
    let user = [
        ("method", request.method),
        ("roles", request.roles),
        ("authorities", request.authorities),
        ("origin", request.origin),
        ("headers", request.headers),
    ];
    let (mappings, simulation) = tokio::join!(
        actuator.get("mappings"),
        actuator.get_with("securityfilterchains", &segments, &user),
    );
    let mappings = mappings.map_err(|error| format!("{error:#}"))?;
    let handlers = Handlers::of(&mappings, request.method, path);
    let gateway = if handlers.finds_controller() {
        None
    } else {
        gateway::explain(actuator, request.method, path).await
    };
    let is_gateway = gateway.is_some();
    let mut lines = vec![gateway.unwrap_or_else(|| handlers.describe(request.method, path))];
    lines.push(match &simulation {
        Ok(result) => format!(
            "Security: {}{}",
            security::simulation(result),
            security::cors(result, request.origin)
        ),
        Err(_) => "Security: unknown, add spring-security-inspector to the application to see it: https://github.com/nyszyedel/spring-security-inspector".to_owned(),
    });
    if let Ok(result) = &simulation
        && let Some(line) = csrf(request.method, result)
    {
        lines.push(line);
    }
    if matches!(&simulation, Ok(result) if result["granted"] == true)
        && let Ok(report) = actuator.get("securityfilterchains").await
        && let Some(line) = hidden_errors(&report)
    {
        lines.push(line);
    }
    if !is_gateway && let Some(pattern) = handlers.pattern() {
        lines.push(history(actuator, request.method, pattern).await);
    }
    if let Some(method) = handlers.method()
        && let Ok(log) = actuator.tail("logfile", exceptions::LOG_BYTES).await
    {
        let failures = exceptions::problems(&log, &method);
        lines.extend(failures.iter().map(|failure| format!("Failed: {failure}")));
    }
    Ok(lines.join("\n"))
}

struct Handlers<'a> {
    matching: Option<mappings::Route<'a>>,
    other_methods: Vec<&'a str>,
}

impl<'a> Handlers<'a> {
    fn of(mappings: &'a Value, method: &str, path: &str) -> Self {
        let mut candidates: Vec<mappings::Route> = mappings::routes(mappings)
            .filter(|route| matches(route.pattern, path))
            .collect();
        candidates.sort_by(|left, right| specificity(left.pattern, right.pattern));
        let accepts = |route: &mappings::Route| {
            route.methods.is_empty()
                || route.methods.contains(&method)
                || method == "HEAD" && route.methods.contains(&"GET")
        };
        let mut other_methods: Vec<&str> = candidates
            .iter()
            .filter(|route| !accepts(route))
            .flat_map(|route| route.methods.iter().copied())
            .collect();
        other_methods.sort_unstable();
        other_methods.dedup();
        Self {
            matching: candidates.into_iter().find(accepts),
            other_methods,
        }
    }

    fn describe(&self, method: &str, path: &str) -> String {
        let others = self.other_methods.join(", ");
        match &self.matching {
            Some(route) if route.is_static() && !others.is_empty() => format!(
                "Handler: none for {method} {path}, the path only exists for {others}, so the answer is 405"
            ),
            Some(route) if route.is_static() => format!(
                "Handler: no controller for {method} {path}. Only {} is left, which answers 404 if there is no such file",
                route.handler
            ),
            Some(route) => {
                let mut line = format!("Handler: {} ({})", route.handler, route.pattern);
                for (name, values) in &route.conditions {
                    line.push_str(&format!("\n  only if {name}: {}", values.join(", ")));
                }
                line
            }
            None if !others.is_empty() => format!(
                "Handler: none for {method} {path}, the path only exists for {others}, so the answer is 405"
            ),
            None => format!("Handler: none for {method} {path}, so the answer is 404"),
        }
    }

    fn finds_controller(&self) -> bool {
        self.matching
            .as_ref()
            .is_some_and(|route| !route.is_static())
    }

    fn pattern(&self) -> Option<&'a str> {
        self.matching.as_ref().map(|route| route.pattern)
    }

    /// The controller method as it starts in a stack trace, "Orders.find(" for "Orders#find(long)".
    fn method(&self) -> Option<String> {
        let (class, method) = self.matching.as_ref()?.handler.split_once('#')?;
        Some(format!("{class}.{}(", method.split('(').next()?))
    }
}

/// Versions of spring-security-inspector before 1.0 do not tell whether the chain ignores the path.
fn csrf(method: &str, simulation: &Value) -> Option<String> {
    let known = simulation["csrfTokenRequired"].as_bool();
    if !known.unwrap_or_else(|| needs_csrf_token(method, &simulation["chain"])) {
        return None;
    }
    let mut line = format!(
        "CSRF: the chain checks CSRF tokens, a {method} request without one is rejected with 403 even if access is granted"
    );
    if known.is_none() {
        line.push_str(", unless the chain ignores this path");
    }
    Some(line)
}

fn hidden_errors(report: &Value) -> Option<String> {
    let page = report["hiddenErrors"]["path"].as_str()?;
    Some(format!(
        "Errors: anonymous users may not see {page}, so they get a 401, a 403 or the login page instead of a 400, 404 or 500. Fix: dispatcherTypeMatchers(DispatcherType.ERROR).permitAll() as the first rule"
    ))
}

fn needs_csrf_token(method: &str, chain: &Value) -> bool {
    let checked = chain["filters"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .any(|filter| filter.ends_with(".CsrfFilter") || filter.ends_with(".CsrfWebFilter"));
    checked && !["GET", "HEAD", "TRACE", "OPTIONS"].contains(&method)
}

async fn history(actuator: &Actuator, method: &str, pattern: &str) -> String {
    let uri = format!("uri:{pattern}");
    let method = format!("method:{method}");
    let metric = actuator
        .get_with(
            "metrics",
            &["http.server.requests"],
            &[("tag", &uri), ("tag", &method)],
        )
        .await;
    match metric {
        Ok(metric) => past_requests(&metric),
        Err(_) if actuator.get("metrics").await.is_ok() => {
            "So far: no such request reached the handler".to_owned()
        }
        Err(_) => "So far: unknown, needs the metrics endpoint".to_owned(),
    }
}

fn past_requests(metric: &Value) -> String {
    let statistic = |name: &str| {
        metric["measurements"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|measurement| measurement["statistic"] == name)
            .and_then(|measurement| measurement["value"].as_f64())
            .unwrap_or_default()
    };
    let values = |name: &str| {
        metric["availableTags"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|tag| tag["tag"] == name)
            .and_then(|tag| tag["values"].as_array())
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|value| *value != "none")
            .collect::<Vec<_>>()
            .join(", ")
    };
    let count = statistic("COUNT");
    let mut line = format!(
        "So far: {count} requests, {:.0} ms on average",
        statistic("TOTAL_TIME") * 1000.0 / count.max(1.0)
    );
    for (label, tag) in [("status", "status"), ("exception", "exception")] {
        let values = values(tag);
        if !values.is_empty() {
            line.push_str(&format!(", {label} {values}"));
        }
    }
    line
}

fn segments(path: &str) -> Vec<&str> {
    path.split('/')
        .filter(|segment| !segment.is_empty())
        .collect()
}

/// Whether a Spring path pattern like /orders/{id} or /files/** matches the path.
pub fn matches(pattern: &str, path: &str) -> bool {
    fn all(pattern: &[&str], path: &[&str]) -> bool {
        match pattern.split_first() {
            None => path.is_empty(),
            Some((first, rest)) if takes_rest(first) => {
                (0..=path.len()).any(|taken| all(rest, &path[taken..]))
            }
            Some((first, rest)) => path
                .split_first()
                .is_some_and(|(segment, path)| segment_matches(first, segment) && all(rest, path)),
        }
    }
    all(&segments(pattern), &segments(path))
}

fn takes_rest(segment: &str) -> bool {
    segment == "**" || segment.starts_with("{*")
}

fn segment_matches(pattern: &str, segment: &str) -> bool {
    let literals = literals(pattern);
    let (Some(first), Some(last)) = (literals.first(), literals.last()) else {
        return false;
    };
    if literals.len() == 1 {
        return first == segment;
    }
    let Some(mut rest) = segment.strip_prefix(first.as_str()) else {
        return false;
    };
    for literal in &literals[1..literals.len() - 1] {
        match rest.find(literal.as_str()) {
            Some(start) => rest = &rest[start + literal.len()..],
            None => return false,
        }
    }
    rest.ends_with(last.as_str())
}

/// The text around the variables and wildcards of a segment, e.g. "report-" and ".pdf" for report-{id}.pdf.
fn literals(segment: &str) -> Vec<String> {
    let mut literals = vec![String::new()];
    let mut depth = 0;
    for character in segment.chars() {
        match character {
            '{' => {
                if depth == 0 {
                    literals.push(String::new());
                }
                depth += 1;
            }
            '}' => depth -= 1,
            _ if depth > 0 => {}
            '*' => literals.push(String::new()),
            _ => literals
                .last_mut()
                .expect("starts with one literal")
                .push(character),
        }
    }
    literals
}

/// Orders patterns like Spring does, the most specific first.
fn specificity(left: &str, right: &str) -> Ordering {
    let ranks = |pattern: &str| -> Vec<u8> {
        segments(pattern)
            .into_iter()
            .map(|segment| match literals(segment).as_slice() {
                _ if takes_rest(segment) => 4,
                [_] => 0,
                literals if literals.iter().any(|literal| !literal.is_empty()) => 1,
                _ if segment.starts_with('{') => 2,
                _ => 3,
            })
            .collect()
    };
    ranks(left).cmp(&ranks(right))
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use wiremock::{Mock, MockServer, ResponseTemplate, matchers::path};

    use super::*;
    use crate::actuator::Auth;

    fn mapping(method: &str, pattern: &str, handler: &str) -> Value {
        json!({ "handler": handler, "predicate": pattern, "details": { "requestMappingConditions": {
            "methods": [method], "patterns": [pattern], "consumes": [{ "mediaType": "application/json", "negated": false }]
        } } })
    }

    fn mappings() -> Value {
        json!({ "contexts": { "application": { "mappings": { "dispatcherServlets": { "dispatcherServlet": [
            mapping("GET", "/orders/{id}", "Orders#order(long)"),
            mapping("GET", "/orders/export", "Orders#export()"),
            mapping("DELETE", "/admin/users/{name}", "Users#delete(String)"),
            { "handler": "ResourceHttpRequestHandler [classpath [static/]]", "predicate": "/**" }
        ] } } } } })
    }

    fn handler(method: &str, path: &str) -> String {
        Handlers::of(&mappings(), method, path).describe(method, path)
    }

    #[test]
    fn matches_spring_path_patterns() {
        for (pattern, path, expected) in [
            ("/orders/{id}", "/orders/5", true),
            ("/orders/{id}", "/orders", false),
            ("/orders/{id}", "/orders/5/items", false),
            ("/orders/{id:[0-9]+}", "/orders/5", true),
            ("/files/**", "/files", true),
            ("/files/**", "/files/a/b", true),
            ("/files/{*path}", "/files/a/b", true),
            ("/**/edit", "/orders/5/edit", true),
            ("/reports/{name}.pdf", "/reports/may.pdf", true),
            ("/reports/{name}.pdf", "/reports/may.txt", false),
            ("/a/*b*c", "/a/xbyc", true),
            ("/a/bc{x}c", "/a/bc", false),
            ("/", "/", true),
        ] {
            assert_eq!(matches(pattern, path), expected, "{pattern} {path}");
        }
    }

    #[test]
    fn prefers_the_most_specific_pattern() {
        assert_eq!(
            handler("GET", "/orders/export"),
            "Handler: Orders#export() (/orders/export)\n  only if consumes: application/json"
        );
        assert!(handler("GET", "/orders/5").starts_with("Handler: Orders#order(long)"));
    }

    #[test]
    fn explains_missing_handlers() {
        assert_eq!(
            handler("POST", "/orders/5"),
            "Handler: none for POST /orders/5, the path only exists for GET, so the answer is 405"
        );
        assert_eq!(
            handler("GET", "/payments"),
            "Handler: no controller for GET /payments. Only ResourceHttpRequestHandler [classpath [static/]] is left, which answers 404 if there is no such file"
        );
    }

    #[tokio::test]
    async fn combines_handler_security_and_measurements() {
        let server = MockServer::start().await;
        for (endpoint, body) in [
            ("mappings", mappings()),
            (
                "securityfilterchains/admin/users/bob",
                json!({
                    "method": "DELETE", "path": "/admin/users/bob", "authorities": ["ROLE_USER"], "granted": true,
                    "chain": {
                        "order": 0, "beanName": "api", "requestMatcher": "any request",
                        "filters": ["org.springframework.security.web.csrf.CsrfFilter"]
                    }
                }),
            ),
            (
                "metrics/http.server.requests",
                json!({
                    "measurements": [{ "statistic": "COUNT", "value": 4.0 }, { "statistic": "TOTAL_TIME", "value": 0.2 }],
                    "availableTags": [{ "tag": "status", "values": ["403"] }, { "tag": "exception", "values": ["none"] }]
                }),
            ),
        ] {
            Mock::given(path(format!("/actuator/{endpoint}")))
                .respond_with(ResponseTemplate::new(200).set_body_json(body))
                .mount(&server)
                .await;
        }
        let actuator = Actuator::new(&format!("{}/actuator", server.uri()), Auth::None).unwrap();
        let request = Request {
            method: "DELETE",
            path: "/admin/users/bob?force=true",
            roles: "USER",
            authorities: "",
            origin: "",
            headers: "",
        };
        assert_eq!(
            explain(&actuator, &request).await.unwrap(),
            "Handler: Users#delete(String) (/admin/users/{name})\n  only if consumes: application/json\n\
             Security: DELETE /admin/users/bob by a user with ROLE_USER: GRANTED\n  handled by #0 api for any request\n\
             CSRF: the chain checks CSRF tokens, a DELETE request without one is rejected with 403 even if access is granted, unless the chain ignores this path\n\
             So far: 4 requests, 50 ms on average, status 403"
        );
    }

    #[tokio::test]
    async fn shows_the_exceptions_of_the_controller_method() {
        let server = MockServer::start().await;
        let failure = |method: &str| {
            format!(
                "ERROR failed\njava.lang.IllegalStateException: {method} broke\n\tat Stock.check(Stock.java:7)\n\tat Orders.{method}(Orders.java:9)\n"
            )
        };
        let log = failure("order") + &failure("export");
        Mock::given(path("/actuator/mappings"))
            .respond_with(ResponseTemplate::new(200).set_body_json(mappings()))
            .mount(&server)
            .await;
        Mock::given(path("/actuator/logfile"))
            .respond_with(ResponseTemplate::new(200).set_body_string(log))
            .mount(&server)
            .await;
        let actuator = Actuator::new(&format!("{}/actuator", server.uri()), Auth::None).unwrap();
        let request = Request {
            method: "GET",
            path: "/orders/5",
            roles: "",
            authorities: "",
            origin: "",
            headers: "",
        };
        let answer = explain(&actuator, &request).await.unwrap();
        assert!(
            answer.ends_with("\nFailed: 1x java.lang.IllegalStateException: order broke at Stock.check(Stock.java:7)"),
            "{answer}"
        );
    }

    #[tokio::test]
    async fn tells_missing_metrics_from_missing_requests() {
        let server = MockServer::start().await;
        let actuator = Actuator::new(&format!("{}/actuator", server.uri()), Auth::None).unwrap();
        assert_eq!(
            history(&actuator, "GET", "/orders").await,
            "So far: unknown, needs the metrics endpoint"
        );
        Mock::given(path("/actuator/metrics"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "names": [] })))
            .mount(&server)
            .await;
        assert_eq!(
            history(&actuator, "GET", "/orders").await,
            "So far: no such request reached the handler"
        );
    }

    #[test]
    fn trusts_the_inspector_about_csrf_tokens() {
        let simulation = |required: Value| {
            json!({
                "chain": { "filters": ["org.springframework.security.web.csrf.CsrfFilter"] },
                "csrfTokenRequired": required
            })
        };
        assert_eq!(csrf("POST", &simulation(json!(false))), None);
        assert!(
            csrf("POST", &simulation(json!(true)))
                .unwrap()
                .ends_with("even if access is granted")
        );
        assert!(
            csrf("POST", &simulation(Value::Null))
                .unwrap()
                .ends_with("unless the chain ignores this path")
        );
    }

    #[test]
    fn warns_that_errors_arrive_as_a_missing_login() {
        let report = json!({ "hiddenErrors": { "path": "/error", "chain": "api" } });
        assert!(hidden_errors(&report).unwrap().starts_with(
            "Errors: anonymous users may not see /error, so they get a 401, a 403 or the login page"
        ));
        assert_eq!(hidden_errors(&json!({ "hiddenErrors": null })), None);
        assert_eq!(hidden_errors(&json!({})), None);
    }
}
