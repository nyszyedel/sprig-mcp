use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

/// Modules of Spring Modulith with what they use and who uses them.
pub fn summarize(modules: &Value, query: Option<&str>) -> String {
    let needle = query.unwrap_or_default().to_lowercase();
    let mut users: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for (name, module) in all(modules) {
        for (target, _) in dependencies(module) {
            users.entry(target).or_default().insert(name);
        }
    }
    let mut lines = Vec::new();
    for (name, module) in all(modules) {
        let package = module["basePackage"].as_str().unwrap_or("?");
        if !name.to_lowercase().contains(&needle) && !package.to_lowercase().contains(&needle) {
            continue;
        }
        lines.push(format!("{name} ({package})"));
        for (target, kinds) in dependencies(module) {
            lines.push(format!("  uses {target}: {}", kinds.join(", ")));
        }
        if let Some(users) = users.get(name) {
            let users: Vec<&str> = users.iter().copied().collect();
            lines.push(format!("  used by {}", users.join(", ")));
        }
    }
    if lines.is_empty() {
        return match query {
            Some(query) => format!("No module contains '{query}'."),
            None => "The application has no modules.".to_owned(),
        };
    }
    lines.join("\n")
}

fn all(modules: &Value) -> impl Iterator<Item = (&str, &Value)> {
    modules
        .as_object()
        .into_iter()
        .flatten()
        .map(|(name, module)| (name.as_str(), module))
}

/// The modules another one uses, and how, e.g. through its beans or its events.
fn dependencies(module: &Value) -> impl Iterator<Item = (&str, Vec<String>)> {
    module["dependencies"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|dependency| {
            let kinds = dependency["types"].as_array().into_iter().flatten();
            let kinds = kinds.filter_map(Value::as_str).map(kind).collect();
            Some((dependency["target"].as_str()?, kinds))
        })
}

fn kind(name: &str) -> String {
    match name {
        "USES_COMPONENT" => "its beans".to_owned(),
        "EVENT_LISTENER" => "listens to its events".to_owned(),
        "ENTITY" => "its entities".to_owned(),
        "DEFAULT" => "its types".to_owned(),
        other => other.to_lowercase().replace('_', " "),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn shop() -> Value {
        json!({
            "inventory": {
                "displayName": "Inventory",
                "basePackage": "com.example.inventory",
                "dependencies": [{ "types": ["EVENT_LISTENER"], "target": "order" }]
            },
            "order": {
                "displayName": "Order",
                "basePackage": "com.example.order",
                "dependencies": [{ "types": ["USES_COMPONENT", "DEFAULT"], "target": "payment" }]
            },
            "payment": { "basePackage": "com.example.payment", "dependencies": [] }
        })
    }

    #[test]
    fn shows_dependencies_in_both_directions() {
        assert_eq!(
            summarize(&shop(), None),
            "inventory (com.example.inventory)\n  \
             uses order: listens to its events\n\
             order (com.example.order)\n  \
             uses payment: its beans, its types\n  \
             used by inventory\n\
             payment (com.example.payment)\n  \
             used by order"
        );
    }

    #[test]
    fn filters_by_name_and_package() {
        assert!(summarize(&shop(), Some("example.pay")).starts_with("payment ("));
        assert_eq!(
            summarize(&shop(), Some("mail")),
            "No module contains 'mail'."
        );
        assert_eq!(
            summarize(&json!({}), None),
            "The application has no modules."
        );
    }
}
