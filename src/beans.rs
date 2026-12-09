use std::collections::BTreeMap;

use serde_json::{Map, Value};

const LIMIT: usize = 30;
const PROXY_MARKER: &str = "$$SpringCGLIB$$";

pub fn summarize(beans: &Value, query: &str) -> String {
    let all = all_beans(beans);
    let needle = query.to_lowercase();
    let matches: Vec<(&String, &Value)> = all
        .iter()
        .filter(|(name, bean)| {
            name.to_lowercase().contains(&needle) || type_of(bean).to_lowercase().contains(&needle)
        })
        .map(|(name, bean)| (*name, *bean))
        .collect();
    if matches.is_empty() {
        return format!("No bean name or type contains '{query}'.");
    }
    let mut report: Vec<String> = matches
        .iter()
        .take(LIMIT)
        .map(|(name, bean)| describe(name, bean, &all))
        .collect();
    if matches.len() > LIMIT {
        report.push(format!(
            "... and {} more. Use a more specific query.",
            matches.len() - LIMIT
        ));
    }
    report.join("\n\n")
}

fn all_beans(beans: &Value) -> BTreeMap<&String, &Value> {
    beans["contexts"]
        .as_object()
        .into_iter()
        .flat_map(Map::values)
        .filter_map(|context| context["beans"].as_object())
        .flatten()
        .collect()
}

fn describe(name: &str, bean: &Value, all: &BTreeMap<&String, &Value>) -> String {
    let scope = bean["scope"].as_str().unwrap_or("singleton");
    let mut lines = vec![format!("{name} ({}, {scope})", type_of(bean))];
    let dependencies = names(&bean["dependencies"]);
    if !dependencies.is_empty() {
        lines.push(format!("  depends on: {}", dependencies.join(", ")));
    }
    let users: Vec<&str> = all
        .iter()
        .filter(|(_, other)| names(&other["dependencies"]).contains(&name))
        .map(|(other, _)| other.as_str())
        .collect();
    if !users.is_empty() {
        lines.push(format!("  used by: {}", users.join(", ")));
    }
    lines.join("\n")
}

fn type_of(bean: &Value) -> &str {
    let type_name = bean["type"].as_str().unwrap_or("unknown type");
    type_name
        .find(PROXY_MARKER)
        .map_or(type_name, |proxy| &type_name[..proxy])
}

fn names(value: &Value) -> Vec<&str> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn beans() -> Value {
        json!({ "contexts": { "application": { "beans": {
            "orderService": {
                "type": "com.example.OrderService$$SpringCGLIB$$0",
                "scope": "singleton",
                "dependencies": ["orderRepository"]
            },
            "orderRepository": {
                "type": "com.example.OrderRepository",
                "scope": "singleton",
                "dependencies": []
            },
            "orderController": {
                "type": "com.example.OrderController",
                "scope": "singleton",
                "dependencies": ["orderService"]
            }
        } } } })
    }

    #[test]
    fn describes_matching_bean_with_dependencies_and_users() {
        assert_eq!(
            summarize(&beans(), "OrderService"),
            "orderService (com.example.OrderService, singleton)\n  \
             depends on: orderRepository\n  \
             used by: orderController"
        );
    }

    #[test]
    fn matches_type_ignoring_case() {
        assert_eq!(
            summarize(&beans(), "orderrepository"),
            "orderRepository (com.example.OrderRepository, singleton)\n  \
             used by: orderService"
        );
    }

    #[test]
    fn reports_when_nothing_matches() {
        assert_eq!(
            summarize(&beans(), "payment"),
            "No bean name or type contains 'payment'."
        );
    }

    #[test]
    fn limits_the_number_of_beans() {
        let many: Map<String, Value> = (0..LIMIT + 2)
            .map(|index| {
                (
                    format!("bean{index:02}"),
                    json!({ "type": "com.example.Bean" }),
                )
            })
            .collect();
        let report = summarize(&json!({ "contexts": { "app": { "beans": many } } }), "bean");
        assert!(report.ends_with("... and 2 more. Use a more specific query."));
    }
}
