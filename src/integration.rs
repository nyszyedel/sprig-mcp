use std::collections::HashMap;

use serde_json::Value;

/// Endpoints of Spring Integration with the channels they read from and write to.
pub fn summarize(graph: &Value, query: Option<&str>) -> String {
    let needle = query.unwrap_or_default().to_lowercase();
    let names: HashMap<u64, &str> = nodes(graph)
        .filter_map(|node| Some((node["nodeId"].as_u64()?, name(node))))
        .collect();
    let lines: Vec<String> = nodes(graph)
        .filter(|node| !is_channel(node))
        .map(|node| describe(graph, node, &names))
        .filter(|line| line.to_lowercase().contains(&needle))
        .collect();
    if lines.is_empty() {
        return match query {
            Some(query) => format!("No endpoint or channel contains '{query}'."),
            None => "The application has no integration endpoints.".to_owned(),
        };
    }
    lines.join("\n")
}

/// Endpoints and channels that failed to handle a message since the start.
pub fn problems(graph: &Value) -> Vec<String> {
    nodes(graph)
        .filter_map(|node| {
            let failed = node["sendTimers"]["failures"]["count"]
                .as_u64()
                .filter(|count| *count > 0)?;
            Some(format!(
                "{failed} messages failed in {} since the start, see integration_flows and exceptions",
                name(node)
            ))
        })
        .collect()
}

fn describe(graph: &Value, node: &Value, names: &HashMap<u64, &str>) -> String {
    let id = node["nodeId"].as_u64();
    let links = || graph["links"].as_array().into_iter().flatten();
    let named = |link: &Value, end: &str| {
        let id = link[end].as_u64()?;
        names.get(&id).copied()
    };
    let inputs: Vec<&str> = links()
        .filter(|link| link["to"].as_u64() == id)
        .filter_map(|link| named(link, "from"))
        .collect();
    let outputs: Vec<String> = links()
        .filter(|link| link["from"].as_u64() == id)
        .filter_map(|link| {
            let target = named(link, "to")?;
            Some(match link["type"].as_str() {
                Some("output") | None => target.to_owned(),
                Some(kind) => format!("{target} ({kind})"),
            })
        })
        .collect();
    let mut line = String::new();
    if !inputs.is_empty() {
        line.push_str(&format!("{} -> ", inputs.join(", ")));
    }
    line.push_str(name(node));
    if let Some(kind) = node["componentType"].as_str() {
        line.push_str(&format!(" [{kind}]"));
    }
    if !outputs.is_empty() {
        line.push_str(&format!(" -> {}", outputs.join(", ")));
    }
    let timers = &node["sendTimers"];
    let count = |result: &str| timers[result]["count"].as_u64();
    if let (Some(handled), Some(failed)) = (count("successes"), count("failures")) {
        line.push_str(&format!(": {handled} handled, {failed} failed"));
    }
    line
}

fn nodes(graph: &Value) -> impl Iterator<Item = &Value> {
    graph["nodes"].as_array().into_iter().flatten()
}

fn name(node: &Value) -> &str {
    node["name"].as_str().unwrap_or("?")
}

/// Channels are types like direct-channel, while logging-channel-adapter is an endpoint.
fn is_channel(node: &Value) -> bool {
    node["componentType"]
        .as_str()
        .is_some_and(|kind| kind.ends_with("channel"))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn graph() -> Value {
        let timers = |successes: u64, failures: u64| {
            json!({
                "successes": { "count": successes, "mean": 0.1, "max": 1.0 },
                "failures": { "count": failures, "mean": 0.0, "max": 0.0 }
            })
        };
        json!({
            "contentDescriptor": { "provider": "spring-integration" },
            "nodes": [
                { "nodeId": 1, "name": "orders", "componentType": "direct-channel", "sendTimers": timers(12, 0) },
                { "nodeId": 2, "name": "invoices", "componentType": "queue-channel" },
                { "nodeId": 3, "name": "rejected", "componentType": "publish-subscribe-channel" },
                { "nodeId": 4, "name": "billing", "componentType": "service-activator", "sendTimers": timers(9, 3) },
                { "nodeId": 5, "name": "inbox", "componentType": "file:inbound-channel-adapter" }
            ],
            "links": [
                { "from": 5, "to": 1, "type": "output" },
                { "from": 1, "to": 4, "type": "input" },
                { "from": 4, "to": 2, "type": "output" },
                { "from": 4, "to": 3, "type": "error" }
            ]
        })
    }

    #[test]
    fn shows_the_way_of_a_message() {
        assert_eq!(
            summarize(&graph(), None),
            "orders -> billing [service-activator] -> invoices, rejected (error): 9 handled, 3 failed\n\
             inbox [file:inbound-channel-adapter] -> orders"
        );
        assert_eq!(
            summarize(&graph(), Some("inbox")),
            "inbox [file:inbound-channel-adapter] -> orders"
        );
        assert_eq!(
            summarize(&graph(), Some("mail")),
            "No endpoint or channel contains 'mail'."
        );
    }

    #[test]
    fn reports_endpoints_with_failed_messages() {
        assert_eq!(
            problems(&graph()),
            ["3 messages failed in billing since the start, see integration_flows and exceptions"]
        );
    }
}
