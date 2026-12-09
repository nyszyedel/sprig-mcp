use serde_json::Value;

pub fn names(list: &Value) -> Vec<&str> {
    list["names"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}

pub fn matching_names(list: &Value, query: Option<&str>) -> String {
    let needle = query.unwrap_or_default().to_lowercase();
    let matches: Vec<&str> = names(list)
        .into_iter()
        .filter(|name| name.to_lowercase().contains(&needle))
        .collect();
    if matches.is_empty() {
        return format!("No metric name contains '{}'.", query.unwrap_or_default());
    }
    format!(
        "Metrics (call again with one exact name to get its values):\n{}",
        matches.join("\n")
    )
}

pub fn detail(metric: &Value) -> String {
    let name = metric["name"].as_str().unwrap_or("?");
    let mut header = name.to_owned();
    if let Some(unit) = metric["baseUnit"].as_str() {
        header.push_str(&format!(" ({unit})"));
    }
    if let Some(description) = metric["description"].as_str() {
        header.push_str(&format!(": {description}"));
    }
    let mut lines = vec![header];
    for measurement in metric["measurements"].as_array().into_iter().flatten() {
        lines.push(format!(
            "  {} = {}",
            measurement["statistic"].as_str().unwrap_or("?"),
            number(&measurement["value"])
        ));
    }
    let tags: Vec<String> = metric["availableTags"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|tag| {
            let values: Vec<&str> = tag["values"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            format!(
                "  {}: {}",
                tag["tag"].as_str().unwrap_or("?"),
                values.join(", ")
            )
        })
        .collect();
    if !tags.is_empty() {
        lines.push("Tags to narrow it down, e.g. \"name:value\":".to_owned());
        lines.extend(tags);
    }
    lines.join("\n")
}

fn number(value: &Value) -> String {
    match value.as_f64() {
        Some(number) => number.to_string(),
        None => value.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn list() -> Value {
        json!({ "names": ["http.server.requests", "jvm.memory.max", "jvm.memory.used"] })
    }

    #[test]
    fn lists_names_containing_the_query() {
        assert_eq!(
            matching_names(&list(), Some("Memory")),
            "Metrics (call again with one exact name to get its values):\n\
             jvm.memory.max\n\
             jvm.memory.used"
        );
        assert_eq!(
            matching_names(&list(), Some("kafka")),
            "No metric name contains 'kafka'."
        );
    }

    #[test]
    fn describes_measurements_and_tags() {
        let metric = json!({
            "name": "jvm.memory.used",
            "description": "The amount of used memory",
            "baseUnit": "bytes",
            "measurements": [{ "statistic": "VALUE", "value": 4.1786416E7 }],
            "availableTags": [{ "tag": "area", "values": ["heap", "nonheap"] }]
        });
        assert_eq!(
            detail(&metric),
            "jvm.memory.used (bytes): The amount of used memory\n  \
             VALUE = 41786416\n\
             Tags to narrow it down, e.g. \"name:value\":\n  \
             area: heap, nonheap"
        );
    }
}
