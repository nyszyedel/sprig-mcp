use serde_json::Value;

const LIMIT: usize = 30;

/// Values of the @ConfigurationProperties beans, including defaults no property source sets.
pub fn summarize(configprops: &Value, query: &str) -> Option<String> {
    let needle = normalize(query);
    let mut lines: Vec<String> = beans(configprops)
        .flat_map(|bean| {
            let mut values = Vec::new();
            let prefix = bean["prefix"].as_str().unwrap_or_default();
            flatten(prefix, &bean["properties"], &bean["inputs"], &mut values);
            values
        })
        .filter(|(name, _)| normalize(name).contains(&needle))
        .map(|(name, value)| format!("{name} = {value}"))
        .collect();
    lines.sort();
    lines.dedup();
    if lines.is_empty() {
        return None;
    }
    let more = lines.len().saturating_sub(LIMIT);
    lines.truncate(LIMIT);
    if more > 0 {
        lines.push(format!("... and {more} more. Use a more specific query."));
    }
    Some(lines.join("\n"))
}

fn beans(configprops: &Value) -> impl Iterator<Item = &Value> {
    configprops["contexts"]
        .as_object()
        .into_iter()
        .flat_map(|contexts| contexts.values())
        .filter_map(|context| context["beans"].as_object())
        .flat_map(|beans| beans.values())
}

fn flatten(name: &str, value: &Value, input: &Value, values: &mut Vec<(String, String)>) {
    match value {
        Value::Object(properties) => {
            for (key, value) in properties {
                flatten(&format!("{name}.{key}"), value, &input[key], values);
            }
        }
        Value::Array(elements) => {
            for (index, value) in elements.iter().enumerate() {
                flatten(&format!("{name}[{index}]"), value, &input[index], values);
            }
        }
        Value::Null => {}
        _ => {
            let value = value
                .as_str()
                .map_or_else(|| value.to_string(), str::to_owned);
            let origin = input["origin"].as_str().unwrap_or("default");
            values.push((name.to_owned(), format!("{value} ({origin})")));
        }
    }
}

/// Actuator reports camel case names, properties are usually written in kebab case.
fn normalize(name: &str) -> String {
    name.replace('-', "").to_lowercase()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn configprops() -> Value {
        json!({ "contexts": { "application": { "beans": {
            "server-ServerProperties": {
                "prefix": "server",
                "properties": { "port": 8080, "maxHttpRequestHeaderSize": "8192B", "servlet": { "encoding": {} } },
                "inputs": {
                    "port": { "value": "8080", "origin": "application.properties - 1:13" },
                    "maxHttpRequestHeaderSize": {},
                    "servlet": { "encoding": {} }
                }
            },
            "shop-Shop": {
                "prefix": "shop",
                "properties": { "countries": ["AT", "DE"] },
                "inputs": { "countries": [{}, {}] }
            }
        } } } })
    }

    #[test]
    fn tells_defaults_from_configured_values() {
        assert_eq!(
            summarize(&configprops(), "server").unwrap(),
            "server.maxHttpRequestHeaderSize = 8192B (default)\n\
             server.port = 8080 (application.properties - 1:13)"
        );
    }

    #[test]
    fn finds_kebab_case_names() {
        assert_eq!(
            summarize(&configprops(), "server.max-http-request-header-size").unwrap(),
            "server.maxHttpRequestHeaderSize = 8192B (default)"
        );
    }

    #[test]
    fn lists_elements_and_reports_no_match() {
        assert_eq!(
            summarize(&configprops(), "countries").unwrap(),
            "shop.countries[0] = AT (default)\nshop.countries[1] = DE (default)"
        );
        assert_eq!(summarize(&configprops(), "kafka"), None);
    }
}
