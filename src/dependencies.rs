use std::collections::{HashMap, HashSet, VecDeque};

use serde_json::Value;

const LIMIT: usize = 30;

/// Libraries of a CycloneDX SBOM.
pub fn summarize(sbom: &Value, query: &str) -> String {
    let Some(components) = sbom["components"].as_array() else {
        return "The application's SBOM is not in CycloneDX JSON format.".to_owned();
    };
    let needle = query.to_lowercase();
    let users = users(sbom);
    let mut found: Vec<String> = components
        .iter()
        .filter(|component| coordinates(component).to_lowercase().contains(&needle))
        .map(|component| {
            let mut line = coordinates(component);
            let path = path(sbom, component, &users);
            if !path.is_empty() {
                line.push_str(&format!(" (via {})", path.join(" > ")));
            }
            line
        })
        .collect();
    if found.is_empty() {
        return format!(
            "None of the {} libraries contains '{query}'.",
            components.len()
        );
    }
    found.sort();
    let more = found.len().saturating_sub(LIMIT);
    found.truncate(LIMIT);
    if more > 0 {
        found.push(format!("... and {more} more. Use a more specific query."));
    }
    found.join("\n")
}

fn coordinates(component: &Value) -> String {
    let name = component["name"].as_str().unwrap_or("?");
    let version = component["version"].as_str().unwrap_or("?");
    match component["group"].as_str() {
        Some(group) if !group.is_empty() => format!("{group}:{name} {version}"),
        _ => format!("{name} {version}"),
    }
}

fn users(sbom: &Value) -> HashMap<&str, Vec<&str>> {
    let mut users: HashMap<&str, Vec<&str>> = HashMap::new();
    for dependency in sbom["dependencies"].as_array().into_iter().flatten() {
        let Some(user) = dependency["ref"].as_str() else {
            continue;
        };
        for used in dependency["dependsOn"].as_array().into_iter().flatten() {
            users
                .entry(used.as_str().unwrap_or_default())
                .or_default()
                .push(user);
        }
    }
    users
}

/// Shortest way from a direct dependency of the application to the component, empty for direct dependencies.
fn path(sbom: &Value, component: &Value, users: &HashMap<&str, Vec<&str>>) -> Vec<String> {
    let application = sbom["metadata"]["component"]["bom-ref"].as_str();
    let start = component["bom-ref"].as_str().unwrap_or_default();
    let mut queue = VecDeque::from([vec![start]]);
    let mut seen = HashSet::from([start]);
    while let Some(way) = queue.pop_front() {
        for &user in users.get(way[way.len() - 1]).into_iter().flatten() {
            if Some(user) == application {
                return way[1..]
                    .iter()
                    .rev()
                    .map(|reference| name(sbom, reference))
                    .collect();
            }
            if seen.insert(user) {
                queue.push_back([way.as_slice(), &[user]].concat());
            }
        }
    }
    Vec::new()
}

fn name(sbom: &Value, reference: &str) -> String {
    sbom["components"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|component| component["bom-ref"] == reference)
        .and_then(|component| component["name"].as_str())
        .unwrap_or(reference)
        .to_owned()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn sbom() -> Value {
        json!({
            "metadata": { "component": { "bom-ref": "app" } },
            "components": [
                { "bom-ref": "web", "group": "org.springframework.boot", "name": "spring-boot-starter-web", "version": "4.2.0" },
                { "bom-ref": "json", "group": "org.springframework.boot", "name": "spring-boot-starter-jackson", "version": "4.2.0" },
                { "bom-ref": "jackson", "group": "tools.jackson.core", "name": "jackson-databind", "version": "3.1.0" },
                { "bom-ref": "local", "name": "legacy", "version": "1.0" }
            ],
            "dependencies": [
                { "ref": "app", "dependsOn": ["web"] },
                { "ref": "web", "dependsOn": ["json"] },
                { "ref": "json", "dependsOn": ["jackson"] },
                { "ref": "jackson", "dependsOn": ["json"] }
            ]
        })
    }

    #[test]
    fn shows_the_version_and_what_brings_a_library_in() {
        assert_eq!(
            summarize(&sbom(), "Databind"),
            "tools.jackson.core:jackson-databind 3.1.0 (via spring-boot-starter-web > spring-boot-starter-jackson)"
        );
    }

    #[test]
    fn shows_direct_and_unconnected_libraries_without_a_path() {
        assert_eq!(
            summarize(&sbom(), "starter-web"),
            "org.springframework.boot:spring-boot-starter-web 4.2.0"
        );
        assert_eq!(summarize(&sbom(), "legacy"), "legacy 1.0");
    }

    #[test]
    fn reports_when_nothing_matches() {
        assert_eq!(
            summarize(&sbom(), "log4j"),
            "None of the 4 libraries contains 'log4j'."
        );
    }

    #[test]
    fn reports_other_formats() {
        assert_eq!(
            summarize(&json!({ "spdxVersion": "SPDX-2.3" }), "log4j"),
            "The application's SBOM is not in CycloneDX JSON format."
        );
    }
}
