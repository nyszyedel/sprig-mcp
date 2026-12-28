use std::iter::repeat_n;

use serde_json::Value;

use crate::{actuator::Actuator, request::matches};

const FILTERS_THAT_REPLACE_THE_PATH: [&str; 4] = [
    "RewritePath",
    "SetPath",
    "RequestHeaderToRequestUri",
    "SetRequestUri",
];

/// Routes of Spring Cloud Gateway in the order it tries them, and which one takes a request.
pub async fn describe(
    actuator: &Actuator,
    method: &str,
    path: Option<&str>,
) -> Result<String, String> {
    let routes = fetch(actuator).await?;
    let routes = parse(&routes);
    if routes.is_empty() {
        return Ok("The gateway has no routes, so it answers everything with 404.".to_owned());
    }
    if let Some(path) = path {
        return Ok(answer(&routes, method, path));
    }
    let mut lines = vec!["Routes in the order they are tried, the first match wins:".to_owned()];
    lines.extend(routes.iter().map(Route::describe));
    lines.extend(unreachable(&routes));
    Ok(lines.join("\n"))
}

/// What the gateway does with a request that no controller handles. None if the application is no gateway.
pub async fn explain(actuator: &Actuator, method: &str, path: &str) -> Option<String> {
    let routes = fetch(actuator).await.ok()?;
    let routes = parse(&routes);
    (!routes.is_empty()).then(|| answer(&routes, method, path))
}

pub fn problems(routes: &Value) -> Vec<String> {
    unreachable(&parse(routes))
}

pub async fn fetch(actuator: &Actuator) -> Result<Value, String> {
    actuator
        .get_with("gateway", &["routes"], &[])
        .await
        .map_err(|error| format!("{error:#}"))
}

struct Route<'a> {
    id: &'a str,
    uri: &'a str,
    order: i64,
    /// Without one, the route takes every path.
    paths: Option<Vec<&'a str>>,
    methods: Option<Vec<&'a str>>,
    /// Predicates that depend on more than method and path.
    others: Vec<&'a str>,
    filters: Vec<&'a str>,
}

impl<'a> Route<'a> {
    fn of(route: &'a Value) -> Self {
        let mut parsed = Self {
            id: route["route_id"].as_str().unwrap_or("?"),
            uri: route["uri"].as_str().unwrap_or("?"),
            order: route["order"].as_i64().unwrap_or_default(),
            paths: None,
            methods: None,
            others: Vec::new(),
            filters: route["filters"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(filter)
                .collect(),
        };
        let predicate = route["predicate"].as_str().unwrap_or_default();
        // Only routes written in Java combine predicates with "or" and "not".
        if predicate.contains(" || ") || predicate.contains('!') {
            parsed.others.push(predicate);
            return parsed;
        }
        for part in predicate.split(" && ").map(without_outer_brackets) {
            if part.is_empty() || part.contains("$$Lambda") {
                continue;
            }
            if parsed.paths.is_none()
                && let Some(paths) = list(part, "Paths: [")
            {
                parsed.paths = Some(paths);
            } else if parsed.methods.is_none()
                && let Some(methods) = list(part, "Methods: [")
            {
                parsed.methods = Some(methods);
            } else {
                parsed.others.push(part);
            }
        }
        parsed
    }

    fn describe(&self) -> String {
        let mut line = format!("{} -> {}, order {}", self.id, self.uri, self.order);
        let mut conditions = Vec::new();
        if let Some(paths) = &self.paths {
            conditions.push(format!("path {}", paths.join(" or ")));
        }
        if let Some(methods) = &self.methods {
            conditions.push(format!("method {}", methods.join(" or ")));
        }
        conditions.extend(self.others.iter().map(|&other| other.to_owned()));
        if conditions.is_empty() {
            conditions.push("any request".to_owned());
        }
        line.push_str(&format!("\n  if {}", conditions.join(", ")));
        if !self.filters.is_empty() {
            line.push_str(&format!("\n  filters: {}", self.filters.join("; ")));
        }
        line
    }

    fn accepts(&self, method: &str, path: &str) -> bool {
        self.takes_path(path)
            && self
                .methods
                .as_ref()
                .is_none_or(|methods| methods.contains(&method))
    }

    fn takes_path(&self, path: &str) -> bool {
        self.paths
            .as_ref()
            .is_none_or(|paths| paths.iter().any(|pattern| matches(pattern, path)))
    }

    /// Whether this route takes every request that the other one would.
    fn covers(&self, other: &Route) -> bool {
        let paths = match (&self.paths, &other.paths) {
            (None, _) => true,
            (Some(_), None) => false,
            (Some(mine), Some(others)) => others
                .iter()
                .all(|other| mine.iter().any(|pattern| pattern_covers(pattern, other))),
        };
        let methods = match (&self.methods, &other.methods) {
            (None, _) => true,
            (Some(_), None) => false,
            (Some(mine), Some(others)) => others.iter().all(|method| mine.contains(method)),
        };
        self.others.is_empty() && paths && methods
    }

    /// The address the request goes to, None if a filter changes it in a way only the gateway knows.
    fn target(&self, path: &str) -> Option<String> {
        let mut path = path.to_owned();
        for filter in &self.filters {
            let (name, value) = filter.split_once(' ').unwrap_or((filter, ""));
            if FILTERS_THAT_REPLACE_THE_PATH.contains(&name) {
                return None;
            }
            let (_, value) = value.split_once(" = ").unwrap_or_default();
            if name == "StripPrefix" {
                let parts = value.parse().ok()?;
                let rest: Vec<&str> = path
                    .split('/')
                    .filter(|segment| !segment.is_empty())
                    .skip(parts)
                    .collect();
                path = format!("/{}", rest.join("/"));
            } else if name == "PrefixPath" {
                path = format!("{}{path}", value.trim_matches('\''));
            }
        }
        // Like the gateway, which only takes scheme, host and port from the route.
        let (scheme, rest) = self.uri.split_once("://")?;
        let host = rest.split('/').next()?;
        Some(format!("{scheme}://{host}{path}"))
    }
}

fn parse(routes: &Value) -> Vec<Route<'_>> {
    let mut routes: Vec<Route> = routes
        .as_array()
        .into_iter()
        .flatten()
        .map(Route::of)
        .collect();
    routes.sort_by_key(|route| route.order);
    routes
}

fn answer(routes: &[Route], method: &str, path: &str) -> String {
    let path = path.split('?').next().unwrap_or_default();
    let mut lines = Vec::new();
    for route in routes.iter().filter(|route| route.accepts(method, path)) {
        let target = match route.target(path) {
            Some(target) => format!("goes to {target}"),
            None => format!(
                "goes to {} with another path, see its filters: {}",
                route.uri,
                route.filters.join("; ")
            ),
        };
        if route.others.is_empty() {
            lines.push(format!(
                "Gateway: {method} {path} takes route {} and {target}",
                route.id
            ));
            return lines.join("\n");
        }
        lines.push(format!(
            "Gateway: {method} {path} takes route {} and {target}, but only if {}. Otherwise:",
            route.id,
            route.others.join(", ")
        ));
    }
    let mut line = format!("Gateway: no route for {method} {path}, so the answer is 404");
    let other_methods: Vec<String> = routes
        .iter()
        .filter(|route| route.takes_path(path) && !route.accepts(method, path))
        .map(|route| {
            let methods = route.methods.as_deref().unwrap_or_default().join(", ");
            format!("{} takes the path for {methods}", route.id)
        })
        .collect();
    if !other_methods.is_empty() {
        line.push_str(&format!(". Route {}", other_methods.join(", ")));
    }
    lines.push(line);
    lines.join("\n")
}

fn unreachable(routes: &[Route]) -> Vec<String> {
    routes
        .iter()
        .enumerate()
        .filter_map(|(index, route)| {
            let earlier = routes[..index]
                .iter()
                .find(|earlier| earlier.covers(route))?;
            Some(format!(
                "Route {} is never used, {} takes all of its requests first. Give {} a lower order",
                route.id, earlier.id, route.id
            ))
        })
        .collect()
}

/// Whether the pattern matches every path the other one matches. In doubt it does not.
fn pattern_covers(pattern: &str, other: &str) -> bool {
    if pattern == other {
        return true;
    }
    let Some(prefix) = pattern.strip_suffix("/**") else {
        return false;
    };
    !prefix.contains(['{', '*', '?'])
        && other
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// The elements of "Paths: [/a, /b], match trailing slash: true".
fn list<'a>(predicate: &'a str, start: &str) -> Option<Vec<&'a str>> {
    let (elements, _) = predicate.strip_prefix(start)?.rsplit_once(']')?;
    Some(elements.split(", ").collect())
}

/// Splitting "((a && b) && c)" leaves brackets without their counterpart.
fn without_outer_brackets(part: &str) -> &str {
    let opened = part.matches('(').count();
    let closed = part.matches(')').count();
    let part = part.trim();
    let mut part = repeat_n('(', opened.saturating_sub(closed)).fold(part, |part, bracket| {
        part.strip_prefix(bracket).unwrap_or(part)
    });
    for _ in 0..closed.saturating_sub(opened) {
        part = part.strip_suffix(')').unwrap_or(part);
    }
    part
}

/// "StripPrefix parts = 1" from "[[StripPrefix parts = 1], order = 1]".
fn filter(text: &str) -> &str {
    text.strip_prefix("[[")
        .and_then(|text| text.rsplit_once("], order = "))
        .map_or(text, |(filter, _)| filter)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const LAMBDA: &str = "RouteDefinitionRouteLocator$$Lambda/0x00003fc0019f5800";

    /// As Spring Cloud Gateway 5 answers.
    fn shop() -> Value {
        json!([
            {
                "route_id": "orders", "uri": "http://orders:8080", "order": 0,
                "predicate": format!("(({LAMBDA} && Paths: [/api/orders/**], match trailing slash: true) && Methods: [GET, POST])"),
                "filters": ["[[StripPrefix parts = 1], order = 1]", "[[PrefixPath prefix = '/v2'], order = 2]"]
            },
            {
                "route_id": "users", "uri": "http://users:8080", "order": 5,
                "predicate": format!("({LAMBDA} && Paths: [/api/users/{{id}}], match trailing slash: true)"),
                "filters": []
            },
            {
                "route_id": "beta", "uri": "lb://beta", "order": 1,
                "predicate": format!("(({LAMBDA} && Paths: [/api/**], match trailing slash: true) && Header: X-Beta regexp=(yes|on))"),
                "filters": ["[[RewritePath /api/(?<rest>.*) = '/${rest}'], order = 1]"]
            },
            {
                "route_id": "rest", "uri": "http://old:8080/ignored", "order": 2,
                "predicate": format!("({LAMBDA} && Paths: [/api/**, /old], match trailing slash: true)"),
                "filters": []
            }
        ])
    }

    #[test]
    fn lists_routes_in_order() {
        let shop = shop();
        let lines: Vec<String> = parse(&shop).iter().map(Route::describe).collect();
        assert_eq!(
            lines[0],
            "orders -> http://orders:8080, order 0\n  if path /api/orders/**, method GET or POST\n  \
             filters: StripPrefix parts = 1; PrefixPath prefix = '/v2'"
        );
        assert_eq!(
            lines[1],
            "beta -> lb://beta, order 1\n  if path /api/**, Header: X-Beta regexp=(yes|on)\n  \
             filters: RewritePath /api/(?<rest>.*) = '/${rest}'"
        );
        assert!(lines[3].starts_with("users ->"));
    }

    #[test]
    fn finds_the_route_of_a_request() {
        let shop = shop();
        let routes = parse(&shop);
        assert_eq!(
            answer(&routes, "GET", "/api/orders/7?full=true"),
            "Gateway: GET /api/orders/7 takes route orders and goes to http://orders:8080/v2/orders/7"
        );
        let answer = answer(&routes, "GET", "/api/users/7");
        assert!(answer.starts_with(
            "Gateway: GET /api/users/7 takes route beta and goes to lb://beta with another path"
        ));
        assert!(answer.contains("only if Header: X-Beta regexp=(yes|on). Otherwise:\n"));
        assert!(answer.ends_with("takes route rest and goes to http://old:8080/api/users/7"));
    }

    #[test]
    fn explains_why_there_is_no_route() {
        let shop = shop();
        let routes = &parse(&shop)[..1];
        assert_eq!(
            answer(routes, "DELETE", "/api/orders/7"),
            "Gateway: no route for DELETE /api/orders/7, so the answer is 404. Route orders takes the path for GET, POST"
        );
        assert_eq!(
            answer(routes, "GET", "/"),
            "Gateway: no route for GET /, so the answer is 404"
        );
    }

    #[test]
    fn reports_routes_behind_one_that_takes_everything() {
        assert_eq!(
            problems(&shop()),
            [
                "Route users is never used, rest takes all of its requests first. Give users a lower order"
            ]
        );
    }

    #[test]
    fn a_wildcard_covers_only_its_own_segments() {
        assert!(pattern_covers("/api/**", "/api/{id}"));
        assert!(pattern_covers("/**", "/api"));
        assert!(!pattern_covers("/api/**", "/apis/{id}"));
        assert!(!pattern_covers("/api/*", "/api/{id}"));
        assert!(!pattern_covers("/{tenant}/**", "/api/users"));
    }

    #[test]
    fn does_not_guess_about_routes_written_in_java() {
        let routes = json!([
            { "route_id": "java", "uri": "http://a", "order": 0, "predicate": "(Paths: [/a], match trailing slash: true || Methods: [GET])", "filters": [] },
            { "route_id": "a", "uri": "http://b", "order": 1, "predicate": "Paths: [/a], match trailing slash: true", "filters": [] }
        ]);
        assert!(problems(&routes).is_empty());
        let answer = answer(&parse(&routes), "GET", "/a");
        assert!(answer.contains("route java and goes to http://a/a, but only if (Paths: [/a]"));
    }
}
