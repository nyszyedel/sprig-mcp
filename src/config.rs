use std::collections::BTreeSet;

use serde_json::{Map, Value};

const LIMIT: usize = 30;
const MASK: &str = "******";

struct Source<'a> {
    name: &'a str,
    properties: &'a Map<String, Value>,
}

impl<'a> Source<'a> {
    fn is_environment(&self) -> bool {
        self.name.ends_with("systemEnvironment")
    }

    fn is_machine_specific(&self) -> bool {
        self.is_environment()
            || [
                "systemProperties",
                "server.ports",
                "applicationInfo",
                "Management Server",
            ]
            .contains(&self.name)
    }

    fn get(&self, name: &str) -> Option<&'a Value> {
        self.properties.get(name).or_else(|| {
            self.properties
                .iter()
                .find(|(variable, _)| self.is_environment() && sets(variable, name))
                .map(|(_, property)| property)
        })
    }
}

pub fn summarize(env: &Value, query: &str) -> Option<String> {
    let sources = property_sources(env);
    let names = matching_names(&sources, query);
    if names.is_empty() {
        return None;
    }
    let mut report: Vec<String> = names
        .iter()
        .take(LIMIT)
        .map(|name| describe(name, &sources))
        .collect();
    if names.len() > LIMIT {
        report.push(format!(
            "... and {} more. Use a more specific query.",
            names.len() - LIMIT
        ));
    }
    if report.iter().any(|entry| entry.contains(MASK)) {
        report.push(
            "Values are masked. Set management.endpoint.env.show-values=always (or when-authorized) to see them."
                .to_owned(),
        );
    }
    Some(report.join("\n\n"))
}

/// Properties with a different effective value in two applications. Leaves out what only the JVM or shell defines.
pub fn compare(left: (&str, &Value), right: (&str, &Value), query: &str) -> String {
    let sources = [property_sources(left.1), property_sources(right.1)];
    let needle = query.to_lowercase();
    let names: BTreeSet<&str> = sources
        .iter()
        .flatten()
        .filter(|source| !source.is_machine_specific())
        .flat_map(|source| source.properties.keys())
        .map(String::as_str)
        .filter(|name| name.to_lowercase().contains(&needle))
        .collect();
    let mut masked = 0;
    let mut differences = Vec::new();
    for name in names {
        let [ours, theirs] = [&sources[0], &sources[1]].map(|sources| effective(name, sources));
        if [&ours, &theirs].map(|value| value.as_deref()) == [Some(MASK); 2] {
            masked += 1;
        } else if ours != theirs {
            let [ours, theirs] =
                [ours, theirs].map(|value| value.unwrap_or_else(|| "not set".to_owned()));
            differences.push(format!(
                "{name}\n  {}: {ours}\n  {}: {theirs}",
                left.0, right.0
            ));
        }
    }
    let more = differences.len().saturating_sub(LIMIT);
    differences.truncate(LIMIT);
    if more > 0 {
        differences.push(format!("... and {more} more. Use a more specific query."));
    }
    if differences.is_empty() {
        differences.push(format!(
            "No different values in {} and {}.",
            left.0, right.0
        ));
    }
    if masked > 0 {
        differences.push(format!(
            "{masked} properties are masked in both and may differ. Set management.endpoint.env.show-values=always (or when-authorized) to compare them."
        ));
    }
    differences.join("\n")
}

fn effective(name: &str, sources: &[Source]) -> Option<String> {
    sources
        .iter()
        .find_map(|source| source.get(name))
        .map(value)
}

fn property_sources(env: &Value) -> Vec<Source<'_>> {
    env["propertySources"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|source| {
            Some(Source {
                name: source["name"].as_str()?,
                properties: source["properties"].as_object()?,
            })
        })
        .collect()
}

fn matching_names<'a>(sources: &[Source<'a>], query: &str) -> Vec<&'a str> {
    let needle = query.to_lowercase();
    let (environment, others): (Vec<&Source>, Vec<&Source>) =
        sources.iter().partition(|source| source.is_environment());
    let mut names: Vec<&str> = others
        .iter()
        .flat_map(|source| source.properties.keys())
        .map(String::as_str)
        .filter(|name| name.to_lowercase().contains(&needle))
        .collect();
    let variables: Vec<&str> = environment
        .iter()
        .flat_map(|source| source.properties.keys())
        .map(String::as_str)
        .filter(|variable| {
            variable.to_lowercase().contains(&needle)
                || ["", "_"]
                    .iter()
                    .any(|dash| variable.contains(&variable_name(query, dash)))
        })
        .filter(|variable| !names.iter().any(|name| sets(variable, name)))
        .collect();
    names.extend(variables);
    names.sort_unstable();
    names.dedup();
    names
}

/// Whether Spring Boot binds the environment variable to the property, e.g. SHOP_PAYMENTURL to shop.payment-url.
fn sets(variable: &str, property: &str) -> bool {
    let variable = variable.trim_end_matches('_');
    variable == variable_name(property, "") || variable == variable_name(property, "_")
}

fn variable_name(property: &str, dash: &str) -> String {
    property
        .split(['.', '[', ']'])
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("_")
        .replace('-', dash)
        .to_uppercase()
}

fn describe(name: &str, sources: &[Source]) -> String {
    let mut definitions = sources
        .iter()
        .filter_map(|source| Some((source.name, source.get(name)?)));
    let Some((source, property)) = definitions.next() else {
        return name.to_owned();
    };
    let mut lines = vec![format!("{name} = {}", definition(source, property))];
    lines.extend(
        definitions
            .map(|(source, property)| format!("  overrides {}", definition(source, property))),
    );
    lines.join("\n")
}

fn value(property: &Value) -> String {
    match &property["value"] {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn definition(source: &str, property: &Value) -> String {
    let value = value(property);
    match property["origin"].as_str() {
        Some(origin) => format!("{value} (from {source}, {origin})"),
        None => format!("{value} (from {source})"),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn env() -> Value {
        json!({ "propertySources": [
            { "name": "server.ports", "properties": {} },
            { "name": "systemProperties", "properties": {
                "server.port": { "value": "9090" }
            } },
            { "name": "Config resource 'class path resource [application.properties]'", "properties": {
                "server.port": { "value": "8080", "origin": "class path resource [application.properties] - 1:13" },
                "spring.datasource.url": { "value": "******", "origin": "class path resource [application.properties] - 2:23" }
            } },
            { "name": "systemEnvironment" }
        ] })
    }

    #[test]
    fn shows_effective_value_and_overridden_definitions() {
        assert_eq!(
            summarize(&env(), "server.port").unwrap(),
            "server.port = 9090 (from systemProperties)\n  \
             overrides 8080 (from Config resource 'class path resource [application.properties]', class path resource [application.properties] - 1:13)"
        );
    }

    #[test]
    fn explains_how_to_unmask_values() {
        let report = summarize(&env(), "datasource").unwrap();
        assert!(report.starts_with("spring.datasource.url = ******"));
        assert!(report.ends_with(
            "management.endpoint.env.show-values=always (or when-authorized) to see them."
        ));
    }

    #[test]
    fn reports_when_nothing_matches() {
        assert_eq!(summarize(&env(), "kafka"), None);
    }

    fn env_with_variables(variables: Value) -> Value {
        json!({ "propertySources": [
            { "name": "systemEnvironment", "properties": variables },
            { "name": "application.properties", "properties": {
                "shop.payment-url": { "value": "https://pay.example" },
                "shop.countries[0]": { "value": "AT" }
            } }
        ] })
    }

    #[test]
    fn shows_the_environment_variable_that_overrides_a_property() {
        for variable in ["SHOP_PAYMENTURL", "SHOP_PAYMENT_URL"] {
            let env = env_with_variables(json!({ variable: { "value": "https://env.example" } }));
            assert_eq!(
                summarize(&env, "shop.payment").unwrap(),
                "shop.payment-url = https://env.example (from systemEnvironment)\n  \
                 overrides https://pay.example (from application.properties)"
            );
        }
    }

    #[test]
    fn matches_environment_variables_of_list_elements() {
        for variable in ["SHOP_COUNTRIES_0", "SHOP_COUNTRIES_0_"] {
            let env = env_with_variables(json!({ variable: { "value": "FR" } }));
            assert!(
                summarize(&env, "countries")
                    .unwrap()
                    .starts_with("shop.countries[0] = FR")
            );
        }
    }

    #[test]
    fn finds_environment_variables_by_property_name() {
        let env =
            env_with_variables(json!({ "SPRING_DATASOURCE_URL": { "value": "jdbc:h2:mem:" } }));
        assert_eq!(
            summarize(&env, "spring.datasource.url").unwrap(),
            "SPRING_DATASOURCE_URL = jdbc:h2:mem: (from systemEnvironment)"
        );
    }

    #[test]
    fn compares_effective_values() {
        let staging = env_with_variables(json!({
            "SHOP_PAYMENT_URL": { "value": "https://staging.example" },
            "HOME": { "value": "/root" }
        }));
        let production = env_with_variables(json!({}));
        assert_eq!(
            compare(("staging", &staging), ("production", &production), ""),
            "shop.payment-url\n  staging: https://staging.example\n  production: https://pay.example"
        );
        assert_eq!(
            compare(
                ("staging", &staging),
                ("production", &production),
                "countries"
            ),
            "No different values in staging and production."
        );
    }

    #[test]
    fn compares_missing_and_masked_properties() {
        let empty = json!({ "propertySources": [] });
        assert_eq!(
            compare(("a", &env()), ("b", &empty), "datasource"),
            "spring.datasource.url\n  a: ******\n  b: not set"
        );
        assert_eq!(
            compare(("a", &env()), ("b", &env()), "datasource"),
            "No different values in a and b.\n1 properties are masked in both and may differ. Set management.endpoint.env.show-values=always (or when-authorized) to compare them."
        );
    }
}
