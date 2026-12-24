use serde_json::Value;

const ACTUATOR_HANDLER: &str = "-> Actuator ";
const METHODS: [&str; 7] = ["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS"];

pub fn summarize(mappings: &Value, filter: Option<&str>) -> String {
    let filter = filter.map(str::to_lowercase);
    let mut lines: Vec<String> = all(mappings)
        .filter_map(describe)
        .filter(|line| match &filter {
            Some(filter) => line.to_lowercase().contains(filter),
            None => !line.contains(ACTUATOR_HANDLER),
        })
        .collect();
    lines.sort();
    lines.dedup();
    if lines.is_empty() {
        return "No request mappings found.".to_owned();
    }
    lines.join("\n")
}

/// Mappings of Spring MVC and WebFlux.
fn all(mappings: &Value) -> impl Iterator<Item = &Value> {
    mappings["contexts"]
        .as_object()
        .into_iter()
        .flat_map(|contexts| contexts.values())
        .flat_map(|context| {
            ["dispatcherServlets", "dispatcherHandlers"]
                .into_iter()
                .filter_map(|kind| context["mappings"][kind].as_object())
        })
        .flat_map(|dispatchers| dispatchers.values())
        .filter_map(Value::as_array)
        .flatten()
}

/// One path pattern and what it takes to reach its handler.
pub struct Route<'a> {
    pub methods: Vec<&'a str>,
    pub pattern: &'a str,
    pub handler: &'a str,
    pub conditions: Vec<(&'static str, Vec<String>)>,
}

impl Route<'_> {
    /// Whether the handler serves files instead of calling application code.
    pub fn is_static(&self) -> bool {
        self.handler.starts_with("Resource")
    }
}

pub fn routes(mappings: &Value) -> impl Iterator<Item = Route<'_>> {
    all(mappings).flat_map(|mapping| {
        let (methods, patterns) = route(mapping);
        let handler = mapping["handler"].as_str().unwrap_or("?");
        patterns.into_iter().map(move |pattern| Route {
            methods: methods.clone(),
            pattern,
            handler,
            conditions: conditions(&mapping["details"]["requestMappingConditions"]),
        })
    })
}

fn conditions(details: &Value) -> Vec<(&'static str, Vec<String>)> {
    ["params", "headers", "consumes", "produces"]
        .into_iter()
        .map(|kind| {
            let values = details[kind].as_array().into_iter().flatten();
            (kind, values.map(condition).collect::<Vec<_>>())
        })
        .filter(|(_, values)| !values.is_empty())
        .collect()
}

fn condition(condition: &Value) -> String {
    let not = if condition["negated"] == true {
        "!"
    } else {
        ""
    };
    let name = condition["mediaType"]
        .as_str()
        .or(condition["name"].as_str())
        .unwrap_or("?");
    match condition["value"].as_str() {
        Some(value) => format!("{name}{not}={value}"),
        None => format!("{not}{name}"),
    }
}

fn describe(mapping: &Value) -> Option<String> {
    let handler = mapping["handler"].as_str()?;
    let (methods, patterns) = route(mapping);
    let patterns = if patterns.is_empty() {
        mapping["predicate"].as_str()?.to_owned()
    } else {
        patterns.join(", ")
    };
    let methods = if methods.is_empty() {
        "ANY".to_owned()
    } else {
        methods.join(",")
    };
    Some(format!("{methods} {patterns} -> {handler}"))
}

/// HTTP methods and path patterns, for functional endpoints taken from a predicate like (GET && /orders).
fn route(mapping: &Value) -> (Vec<&str>, Vec<&str>) {
    let conditions = &mapping["details"]["requestMappingConditions"];
    if conditions.is_object() {
        return (
            strings(&conditions["methods"]),
            strings(&conditions["patterns"]),
        );
    }
    let parts: Vec<&str> = mapping["predicate"]
        .as_str()
        .unwrap_or_default()
        .split(" && ")
        .flat_map(|part| part.split(" || "))
        .map(|part| part.trim_matches(['(', ')']))
        .collect();
    let select = |matches: fn(&&str) -> bool| parts.iter().copied().filter(matches).collect();
    (
        select(|part| METHODS.contains(part)),
        select(|part| part.starts_with('/')),
    )
}

fn strings(value: &Value) -> Vec<&str> {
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

    fn mappings() -> Value {
        json!({ "contexts": { "application": { "mappings": { "dispatcherServlets": { "dispatcherServlet": [
            {
                "handler": "com.example.OrderController#cancel(Long)",
                "predicate": "{DELETE [/orders/{id}]}",
                "details": { "requestMappingConditions": { "methods": ["DELETE"], "patterns": ["/orders/{id}"] } }
            },
            {
                "handler": "Actuator web endpoint 'health'",
                "predicate": "{GET [/actuator/health]}",
                "details": { "requestMappingConditions": { "methods": ["GET"], "patterns": ["/actuator/health"] } }
            },
            {
                "handler": "ResourceHttpRequestHandler [classpath [static/]]",
                "predicate": "/**"
            }
        ] } } } } })
    }

    #[test]
    fn lists_application_mappings_without_actuator_endpoints() {
        assert_eq!(
            summarize(&mappings(), None),
            "ANY /** -> ResourceHttpRequestHandler [classpath [static/]]\n\
             DELETE /orders/{id} -> com.example.OrderController#cancel(Long)"
        );
    }

    #[test]
    fn filter_matches_path_method_or_handler_ignoring_case() {
        assert_eq!(
            summarize(&mappings(), Some("ordercontroller")),
            "DELETE /orders/{id} -> com.example.OrderController#cancel(Long)"
        );
        assert_eq!(
            summarize(&mappings(), Some("actuator/health")),
            "GET /actuator/health -> Actuator web endpoint 'health'"
        );
    }

    #[test]
    fn reports_when_nothing_matches() {
        assert_eq!(
            summarize(&mappings(), Some("/payments")),
            "No request mappings found."
        );
    }

    #[test]
    fn lists_webflux_and_functional_mappings() {
        let mappings = json!({ "contexts": { "application": { "mappings": { "dispatcherHandlers": { "webHandler": [
            {
                "handler": "com.example.OrderController#order(long)",
                "predicate": "{GET /orders/{id}}",
                "details": { "requestMappingConditions": { "methods": ["GET"], "patterns": ["/orders/{id}"] } }
            },
            {
                "handler": "com.example.Routes$$Lambda/0x0000@653f399a",
                "predicate": "((GET || HEAD) && /hello)",
                "details": { "handlerFunction": {} }
            }
        ] } } } } });
        assert_eq!(
            summarize(&mappings, None),
            "GET /orders/{id} -> com.example.OrderController#order(long)\n\
             GET,HEAD /hello -> com.example.Routes$$Lambda/0x0000@653f399a"
        );
    }

    #[test]
    fn describes_the_conditions_of_a_route() {
        let details = json!({
            "consumes": [{ "mediaType": "application/json", "negated": true }],
            "headers": [],
            "params": [{ "name": "mode", "value": "full", "negated": false }, { "name": "debug", "value": null, "negated": true }]
        });
        assert_eq!(
            conditions(&details),
            [
                ("params", vec!["mode=full".to_owned(), "!debug".to_owned()]),
                ("consumes", vec!["!application/json".to_owned()])
            ]
        );
    }
}
