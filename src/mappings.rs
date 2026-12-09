use serde_json::Value;

const ACTUATOR_HANDLER: &str = "-> Actuator ";

pub fn summarize(mappings: &Value, filter: Option<&str>) -> String {
    let filter = filter.map(str::to_lowercase);
    let mut lines: Vec<String> = dispatcher_servlet_mappings(mappings)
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

fn dispatcher_servlet_mappings(mappings: &Value) -> impl Iterator<Item = &Value> {
    mappings["contexts"]
        .as_object()
        .into_iter()
        .flat_map(|contexts| contexts.values())
        .filter_map(|context| context["mappings"]["dispatcherServlets"].as_object())
        .flat_map(|servlets| servlets.values())
        .filter_map(Value::as_array)
        .flatten()
}

fn describe(mapping: &Value) -> Option<String> {
    let handler = mapping["handler"].as_str()?;
    let conditions = &mapping["details"]["requestMappingConditions"];
    let patterns = strings(&conditions["patterns"]);
    let patterns = if patterns.is_empty() {
        mapping["predicate"].as_str()?.to_owned()
    } else {
        patterns.join(", ")
    };
    let methods = strings(&conditions["methods"]);
    let methods = if methods.is_empty() {
        "ANY".to_owned()
    } else {
        methods.join(",")
    };
    Some(format!("{methods} {patterns} -> {handler}"))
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
}
