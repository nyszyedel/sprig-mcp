use std::collections::BTreeSet;

use serde_json::{Map, Value};

const LIMIT: usize = 30;
const MASK: &str = "******";
const DDL_AUTO: [&str; 2] = [
    "spring.jpa.properties.hibernate.hbm2ddl.auto",
    "spring.jpa.hibernate.ddl-auto",
];
const IN_MEMORY: [&str; 3] = ["jdbc:h2:mem:", "jdbc:hsqldb:mem:", "jdbc:derby:memory:"];
/// Spring Boot 4 has moved the property.
const INCLUDE_STACKTRACE: [&str; 2] = [
    "spring.web.error.include-stacktrace",
    "server.error.include-stacktrace",
];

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

    fn sets_list(&self, list: &str) -> bool {
        self.properties.keys().any(|name| {
            name == list
                || list_of(name) == Some(list)
                || self.is_environment()
                    && (sets(name, list) || element_variable(name, list).is_some())
        })
    }

    /// The elements of a list that this source defines one by one.
    fn elements(&self, list: &str) -> Option<String> {
        let elements: Vec<String> = (0..)
            .map_while(|index| self.get(&format!("{list}[{index}]")))
            .map(value)
            .collect();
        (!elements.is_empty()).then(|| elements.join(","))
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

/// Settings that are fine on the computer of a developer, but lose or leak data on a server. Fails if the values are masked.
pub fn problems(env: &Value) -> Result<Vec<String>, String> {
    let sources = property_sources(env);
    let mut values = sources
        .iter()
        .flat_map(|source| source.properties.values())
        .map(value)
        .peekable();
    if values.peek().is_none() || values.all(|value| value == MASK) {
        return Err("the values of the env endpoint are masked".to_owned());
    }
    // Developer tools set some of them on purpose, and are not part of a packaged application.
    let sources: Vec<Source> = sources
        .into_iter()
        .filter(|source| source.name != "devtools")
        .collect();
    let first = |names: &[&'static str]| {
        names
            .iter()
            .find_map(|name| Some((*name, effective(name, &sources)?.to_lowercase())))
    };
    let is = |name, expected| first(&[name]).is_some_and(|(_, value)| value == expected);
    let mut problems = Vec::new();

    if let Some((name, value)) = first(&DDL_AUTO)
        && ["create", "create-drop"].contains(&value.as_str())
        && let Some((_, url)) = first(&["spring.datasource.url"])
        && url.starts_with("jdbc:")
        && !IN_MEMORY.iter().any(|database| url.starts_with(database))
    {
        problems.push(format!(
            "{name}={value} deletes all tables of the database whenever the application starts, use validate and a migration tool"
        ));
    }
    if is("spring.h2.console.enabled", "true")
        && is("spring.h2.console.settings.web-allow-others", "true")
    {
        problems.push(
            "spring.h2.console.settings.web-allow-others=true opens the H2 console to other computers, it can run any SQL".to_owned(),
        );
    }
    if let Some((name, value)) = first(&INCLUDE_STACKTRACE)
        && value == "always"
    {
        problems.push(format!(
            "{name}=always sends the stack trace of every error to the client"
        ));
    }
    if first(&["spring.devtools.remote.secret"]).is_some_and(|(_, value)| !value.is_empty()) {
        problems.push(
            "spring.devtools.remote.secret lets everybody who knows the secret replace the code of the application".to_owned(),
        );
    }
    Ok(problems)
}

/// What Spring Cloud reports after it has read the configuration again.
pub fn refreshed(changed: &Value) -> String {
    let names: Vec<&str> = changed
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if names.is_empty() {
        return "Read the configuration again, nothing changed.".to_owned();
    }
    let count = match names.len() {
        1 => "1 property".to_owned(),
        count => format!("{count} properties"),
    };
    format!(
        "Read the configuration again, {count} changed: {}. Beans with @RefreshScope and @ConfigurationProperties use the new values, others keep the old ones until a restart.",
        names.join(", ")
    )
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
        .map(|name| match list_of(name) {
            Some(list) if name.ends_with(']') => list,
            _ => name,
        })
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
    let source = sources
        .iter()
        .find(|source| source.sets_list(list_of(name).unwrap_or(name)))?;
    source
        .get(name)
        .map(value)
        .or_else(|| source.elements(name))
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
        .filter(|variable| {
            !names
                .iter()
                .any(|name| sets(variable, name) || element_variable(variable, name).is_some())
        })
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

/// The list that a property belongs to, e.g. shop.countries for `shop.countries[0]`. Spring Boot takes all elements of a list from the first source that sets one.
fn list_of(name: &str) -> Option<&str> {
    name.match_indices('[').find_map(|(start, _)| {
        let (index, _) = name[start + 1..].split_once(']')?;
        index.parse::<usize>().ok().map(|_| &name[..start])
    })
}

/// Index of the list element that an environment variable sets, e.g. 0 for SHOP_COUNTRIES_0_ and shop.countries.
fn element_variable(variable: &str, list: &str) -> Option<usize> {
    ["", "_"].iter().find_map(|dash| {
        let rest = variable
            .strip_prefix(&variable_name(list, dash))?
            .strip_prefix('_')?;
        rest.split('_').next()?.parse().ok()
    })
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
    let mut definitions = sources.iter().filter_map(|source| {
        let definition = match source.get(name) {
            Some(property) => definition(source.name, property),
            None => format!("{} (from {})", source.elements(name)?, source.name),
        };
        Some((source.name, definition))
    });
    let Some((source, first)) = definitions.next() else {
        return name.to_owned();
    };
    let mut lines = vec![format!("{name} = {first}")];
    lines.extend(definitions.map(|(_, definition)| format!("  overrides {definition}")));
    let list_source =
        list_of(name).and_then(|list| sources.iter().find(|source| source.sets_list(list)));
    if let Some(winner) = list_source.filter(|winner| winner.name != source) {
        lines.push(format!(
            "  not used, all elements of the list come from {}",
            winner.name
        ));
    }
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
    fn names_refreshed_properties() {
        assert_eq!(
            refreshed(&json!([])),
            "Read the configuration again, nothing changed."
        );
        assert!(refreshed(&json!(["pool.size", "mail.host"])).starts_with(
            "Read the configuration again, 2 properties changed: pool.size, mail.host."
        ));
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

    fn env_with_list(variables: Value, list: Value) -> Value {
        json!({ "propertySources": [
            { "name": "systemEnvironment", "properties": variables },
            { "name": "application.properties", "properties": list }
        ] })
    }

    #[test]
    fn a_list_in_the_environment_replaces_the_whole_list() {
        let variables = json!({ "SHOP_COUNTRIES_0_": { "value": "FR" }, "SHOP_COUNTRIES_1_": { "value": "IT" } });
        let env = env_with_list(
            variables,
            json!({ "shop.countries": { "value": "AT,DE,CH" } }),
        );
        assert_eq!(
            summarize(&env, "shop.countries").unwrap(),
            "shop.countries = FR,IT (from systemEnvironment)\n  \
             overrides AT,DE,CH (from application.properties)"
        );
    }

    #[test]
    fn marks_list_elements_that_a_shorter_list_removes() {
        let env = env_with_list(
            json!({ "SHOP_COUNTRIES_0_": { "value": "FR" } }),
            json!({ "shop.countries[0]": { "value": "AT" }, "shop.countries[1]": { "value": "DE" } }),
        );
        assert_eq!(
            summarize(&env, "shop.countries[1]").unwrap(),
            "shop.countries[1] = DE (from application.properties)\n  \
             not used, all elements of the list come from systemEnvironment"
        );
    }

    fn env_with(properties: Value) -> Value {
        json!({ "propertySources": [{ "name": "application.properties", "properties": properties }] })
    }

    #[test]
    fn reports_settings_that_lose_or_leak_data() {
        let env = env_with(json!({
            "spring.jpa.hibernate.ddl-auto": { "value": "create-drop" },
            "spring.datasource.url": { "value": "jdbc:postgresql://db/shop" },
            "spring.h2.console.enabled": { "value": "true" },
            "spring.h2.console.settings.web-allow-others": { "value": true },
            "server.error.include-stacktrace": { "value": "ALWAYS" },
            "spring.devtools.remote.secret": { "value": "******" }
        }));
        let names: Vec<String> = problems(&env)
            .unwrap()
            .iter()
            .map(|problem| problem.split([' ', '=']).next().unwrap().to_owned())
            .collect();
        assert_eq!(
            names,
            [
                "spring.jpa.hibernate.ddl-auto",
                "spring.h2.console.settings.web-allow-others",
                "server.error.include-stacktrace",
                "spring.devtools.remote.secret"
            ]
        );
    }

    #[test]
    fn settings_for_development_are_no_problem() {
        let in_memory = env_with(json!({
            "spring.jpa.hibernate.ddl-auto": { "value": "create-drop" },
            "spring.datasource.url": { "value": "jdbc:h2:mem:shop" },
            "spring.h2.console.enabled": { "value": "true" }
        }));
        let devtools = json!({ "propertySources": [
            { "name": "devtools", "properties": { "spring.web.error.include-stacktrace": { "value": "always" } } }
        ] });
        let overridden = json!({ "propertySources": [
            { "name": "systemEnvironment", "properties": { "SPRING_JPA_HIBERNATE_DDLAUTO": { "value": "validate" } } },
            { "name": "application.properties", "properties": {
                "spring.jpa.hibernate.ddl-auto": { "value": "create" },
                "spring.datasource.url": { "value": "jdbc:postgresql://db/shop" }
            } }
        ] });
        for env in [in_memory, devtools, overridden] {
            assert_eq!(problems(&env), Ok(Vec::new()));
        }
    }

    #[test]
    fn masked_settings_are_not_checked() {
        let masked = env_with(json!({ "spring.jpa.hibernate.ddl-auto": { "value": "******" } }));
        assert!(problems(&masked).is_err());
        assert!(problems(&json!({})).is_err());
    }

    #[test]
    fn compares_lists_however_they_are_written() {
        let elements = env_with_list(
            json!({}),
            json!({ "shop.countries[0]": { "value": "AT" }, "shop.countries[1]": { "value": "DE" } }),
        );
        let joined =
            |variables| env_with_list(variables, json!({ "shop.countries": { "value": "AT,DE" } }));
        assert_eq!(
            compare(("a", &elements), ("b", &joined(json!({}))), ""),
            "No different values in a and b."
        );
        let overridden = joined(json!({ "SHOP_COUNTRIES_0_": { "value": "FR" } }));
        assert_eq!(
            compare(("a", &elements), ("b", &overridden), ""),
            "shop.countries\n  a: AT,DE\n  b: FR"
        );
    }

    #[test]
    fn map_keys_are_not_list_elements() {
        assert_eq!(list_of("shop.prices[a.b]"), None);
        assert_eq!(list_of("shop.items[0].name"), Some("shop.items"));
    }
}
