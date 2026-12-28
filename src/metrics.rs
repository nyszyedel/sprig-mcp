use std::time::Duration;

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

/// How the measurements changed between two readings.
pub fn change(first: &Value, second: &Value, elapsed: Duration) -> String {
    let seconds = elapsed.as_secs_f64();
    let unit = second["baseUnit"].as_str();
    let mut lines = vec![format!(
        "{}{} within {seconds:.1} s",
        second["name"].as_str().unwrap_or("?"),
        unit.map(|unit| format!(" ({unit})")).unwrap_or_default()
    )];
    for after in second["measurements"].as_array().into_iter().flatten() {
        let statistic = after["statistic"].as_str().unwrap_or("?");
        let (Some(from), Some(to)) = (value(first, statistic), after["value"].as_f64()) else {
            continue;
        };
        let mut line = format!("  {statistic} = {from} -> {to}");
        if from == to {
            line.push_str(", unchanged");
        } else if ["COUNT", "TOTAL", "TOTAL_TIME"].contains(&statistic) {
            line.push_str(&format!(", {:+.2} per second", (to - from) / seconds));
        } else {
            line.push_str(&format!(", {:+}", to - from));
        }
        lines.push(line);
    }
    let grown = |statistic| Some(value(second, statistic)? - value(first, statistic)?);
    if let (Some(count), Some(total)) = (grown("COUNT"), grown("TOTAL_TIME"))
        && count > 0.0
    {
        lines.push(format!("  mean of these {count} = {:.4}", total / count));
    }
    lines.join("\n")
}

pub fn value(metric: &Value, statistic: &str) -> Option<f64> {
    metric["measurements"]
        .as_array()?
        .iter()
        .find(|measurement| measurement["statistic"] == statistic)?["value"]
        .as_f64()
}

pub fn tag_values(metric: &Value, name: &str) -> Vec<String> {
    metric["availableTags"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|tag| tag["tag"] == name || tag["tag"] == name.replace('.', "_"))
        .flat_map(|tag| tag["values"].as_array().into_iter().flatten())
        .filter_map(|value| value.as_str().map(str::to_owned))
        .collect()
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

    #[test]
    fn shows_rates_for_counters_and_differences_for_gauges() {
        let reading = |count: f64, max: f64, active: f64| {
            json!({ "name": "http.server.requests", "baseUnit": "seconds", "measurements": [
                { "statistic": "COUNT", "value": count },
                { "statistic": "TOTAL_TIME", "value": count / 50.0 },
                { "statistic": "MAX", "value": max },
                { "statistic": "VALUE", "value": active }
            ] })
        };
        assert_eq!(
            change(
                &reading(100.0, 0.5, 8.0),
                &reading(125.0, 0.5, 3.0),
                Duration::from_secs(10)
            ),
            "http.server.requests (seconds) within 10.0 s\n  \
             COUNT = 100 -> 125, +2.50 per second\n  \
             TOTAL_TIME = 2 -> 2.5, +0.05 per second\n  \
             MAX = 0.5 -> 0.5, unchanged\n  \
             VALUE = 8 -> 3, -5\n  \
             mean of these 25 = 0.0200"
        );
    }
}
