use serde_json::Value;

use crate::certificates;

pub fn summarize(health: &Value) -> String {
    let mut lines = vec![format!("Application: {}", status(health))];
    components("", health, &mut lines);
    if lines.len() == 1 {
        lines.push("Components are hidden, set management.endpoint.health.show-details=always to see them.".to_owned());
    }
    lines.join("\n")
}

fn components(parent: &str, health: &Value, lines: &mut Vec<String>) {
    for (name, component) in health["components"].as_object().into_iter().flatten() {
        let path = format!("{parent}{name}");
        lines.push(format!(
            "{path}: {}{}",
            status(component),
            details(component)
        ));
        components(&format!("{path}/"), component, lines);
    }
}

fn status(health: &Value) -> &str {
    health["status"].as_str().unwrap_or("?")
}

fn details(component: &Value) -> String {
    if let Some(certificates) = certificates::health_details(&component["details"]) {
        return format!(" ({certificates})");
    }
    let details: Vec<String> = component["details"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(key, value)| match value {
            Value::String(text) => format!("{key}={text}"),
            _ => format!("{key}={value}"),
        })
        .collect();
    if details.is_empty() {
        String::new()
    } else {
        format!(" ({})", details.join(", "))
    }
}

/// Components that are not UP, or the application itself when it hides them.
pub fn problems(health: &Value) -> Vec<String> {
    let mut found = Vec::new();
    failing("", health, &mut found);
    if found.is_empty() && !fine(health) {
        found.push(format!(
            "the application is {}, its components are hidden",
            status(health)
        ));
    }
    found
}

fn failing(parent: &str, health: &Value, found: &mut Vec<String>) {
    for (name, component) in health["components"].as_object().into_iter().flatten() {
        let path = format!("{parent}{name}");
        let before = found.len();
        failing(&format!("{path}/"), component, found);
        if found.len() == before && !fine(component) {
            found.push(format!(
                "{path} is {}{}",
                status(component),
                details(component)
            ));
        }
    }
}

fn fine(health: &Value) -> bool {
    matches!(status(health), "UP" | "UNKNOWN")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn lists_components_with_their_details() {
        let health = json!({
            "status": "DOWN",
            "components": {
                "db": { "status": "DOWN", "details": { "error": "java.net.ConnectException: Connection refused" } },
                "ping": { "status": "UP" }
            }
        });
        assert_eq!(
            summarize(&health),
            "Application: DOWN\n\
             db: DOWN (error=java.net.ConnectException: Connection refused)\n\
             ping: UP"
        );
    }

    #[test]
    fn explains_how_to_show_hidden_components() {
        assert_eq!(
            summarize(&json!({ "status": "UP", "groups": ["liveness"] })),
            "Application: UP\nComponents are hidden, set management.endpoint.health.show-details=always to see them."
        );
    }

    #[test]
    fn lists_parts_of_composite_components() {
        let health = json!({
            "status": "UP",
            "components": {
                "db": { "status": "UP", "components": {
                    "orders": { "status": "UP", "details": { "database": "PostgreSQL" } }
                }}
            }
        });
        assert_eq!(
            summarize(&health),
            "Application: UP\ndb: UP\ndb/orders: UP (database=PostgreSQL)"
        );
    }

    #[test]
    fn names_the_innermost_failing_components() {
        let health = json!({
            "status": "DOWN",
            "components": {
                "db": { "status": "DOWN", "components": {
                    "orders": { "status": "UP" },
                    "billing": { "status": "DOWN", "details": { "error": "timeout" } }
                }},
                "ping": { "status": "UP" }
            }
        });
        assert_eq!(problems(&health), ["db/billing is DOWN (error=timeout)"]);
        assert_eq!(
            problems(&json!({ "status": "DOWN" })),
            ["the application is DOWN, its components are hidden"]
        );
        assert!(problems(&json!({ "status": "UP" })).is_empty());
    }
}
