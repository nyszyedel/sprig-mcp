//! Many applications expose only `prometheus` in production. This turns its text into the answers of `metrics`.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

/// Micrometer appends the unit to the name, so jvm.memory.used is jvm_memory_used_bytes.
const UNITS: [&str; 20] = [
    "seconds",
    "bytes",
    "threads",
    "tasks",
    "connections",
    "files",
    "classes",
    "buffers",
    "sessions",
    "messages",
    "events",
    "percent",
    "ratio",
    "rows",
    "entries",
    "operations",
    "records",
    "requests",
    "ms",
    "ns",
];

struct Sample<'a> {
    name: &'a str,
    labels: Vec<(&'a str, String)>,
    value: f64,
}

/// The answer of `/metrics`.
pub fn names(text: &str) -> Value {
    let types: BTreeMap<&str, &str> = types(text).collect();
    let names: BTreeSet<String> = types
        .keys()
        .filter(|name| {
            // The maximum of a timer is a gauge of its own.
            !name
                .strip_suffix("_max")
                .and_then(|timer| types.get(timer))
                .is_some_and(|kind| is_distribution(kind))
        })
        .map(|name| split_unit(name).0.replace('_', "."))
        .collect();
    json!({ "names": names })
}

/// The answer of `/metrics/{name}`, or nothing if there is no such metric with these tags.
pub fn metric(text: &str, name: &str, tags: &[(&str, &str)]) -> Option<Value> {
    let wanted = name.replace(['.', '-'], "_");
    let (family, kind) = types(text)
        .find(|(family, _)| without_total(family) == without_total(&wanted))
        .or_else(|| types(text).find(|(family, _)| split_unit(family).0 == wanted))?;
    let tags: Vec<(String, &str)> = tags
        .iter()
        .filter_map(|(_, tag)| tag.split_once(':'))
        .map(|(key, value)| (key.replace(['.', '-'], "_"), value))
        .collect();
    let unit = split_unit(family).1;
    let statistics: Vec<(String, &str)> = if is_distribution(kind) {
        let total = if unit == Some("seconds") {
            "TOTAL_TIME"
        } else {
            "TOTAL"
        };
        vec![
            (format!("{family}_count"), "COUNT"),
            (format!("{family}_sum"), total),
            (format!("{family}_max"), "MAX"),
        ]
    } else if kind == "counter" {
        vec![(family.to_owned(), "COUNT")]
    } else {
        vec![(family.to_owned(), "VALUE")]
    };

    let mut values: BTreeMap<&str, f64> = BTreeMap::new();
    let mut available: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
    for sample in text.lines().filter_map(sample) {
        let Some((_, statistic)) = statistics.iter().find(|(name, _)| name == sample.name) else {
            continue;
        };
        let matches = tags.iter().all(|(key, value)| {
            sample
                .labels
                .iter()
                .any(|(label, found)| label == key && found == value)
        });
        if !matches || !sample.value.is_finite() {
            continue;
        }
        values
            .entry(statistic)
            .and_modify(|value| {
                *value = if *statistic == "MAX" {
                    value.max(sample.value)
                } else {
                    *value + sample.value
                }
            })
            .or_insert(sample.value);
        for (label, value) in sample.labels {
            if !tags.iter().any(|(key, _)| key == label) {
                available.entry(label).or_default().insert(value);
            }
        }
    }
    if values.is_empty() {
        return None;
    }
    let help = format!("# HELP {family} ");
    let measurements: Vec<Value> = statistics
        .iter()
        .filter_map(|(_, statistic)| {
            let value = values.get(statistic)?;
            Some(json!({ "statistic": statistic, "value": value }))
        })
        .collect();
    let available: Vec<Value> = available
        .into_iter()
        .map(|(tag, values)| json!({ "tag": tag, "values": values }))
        .collect();
    Some(json!({
        "name": name,
        "description": text.lines().find_map(|line| line.strip_prefix(&help)).map(str::trim).filter(|help| !help.is_empty()),
        "baseUnit": unit,
        "measurements": measurements,
        "availableTags": available,
    }))
}

fn types(text: &str) -> impl Iterator<Item = (&str, &str)> {
    text.lines()
        .filter_map(|line| line.strip_prefix("# TYPE ")?.trim().split_once(' '))
}

fn is_distribution(kind: &str) -> bool {
    kind == "summary" || kind == "histogram"
}

fn without_total(name: &str) -> &str {
    name.strip_suffix("_total").unwrap_or(name)
}

/// Keeps names like hikaricp_connections whole, where the last word is not a unit.
fn split_unit(name: &str) -> (&str, Option<&str>) {
    let name = without_total(name);
    match name.rsplit_once('_') {
        Some((rest, unit)) if rest.contains('_') && UNITS.contains(&unit) => (rest, Some(unit)),
        _ => (name, None),
    }
}

fn sample(line: &str) -> Option<Sample<'_>> {
    if line.starts_with('#') {
        return None;
    }
    let end = line.find(['{', ' '])?;
    let (name, mut rest) = line.split_at(end);
    let mut labels = Vec::new();
    if let Some(inside) = rest.strip_prefix('{') {
        rest = inside;
        while !rest.starts_with('}') {
            let (label, after) = rest.trim_start_matches([',', ' ']).split_once("=\"")?;
            let (value, after) = quoted(after)?;
            labels.push((label, value));
            rest = after;
        }
        rest = &rest[1..];
    }
    Some(Sample {
        name,
        labels,
        value: rest.split_whitespace().next()?.parse().ok()?,
    })
}

/// The text up to the closing quote, and what follows it.
fn quoted(text: &str) -> Option<(String, &str)> {
    let mut value = String::new();
    let mut chars = text.char_indices();
    while let Some((index, char)) = chars.next() {
        match char {
            '"' => return Some((value, &text[index + 1..])),
            '\\' => match chars.next()?.1 {
                'n' => value.push('\n'),
                escaped => value.push(escaped),
            },
            _ => value.push(char),
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = r#"# HELP hikaricp_connections Total connections
# TYPE hikaricp_connections gauge
hikaricp_connections{pool="main"} 10.0
# HELP http_server_requests_seconds
# TYPE http_server_requests_seconds histogram
http_server_requests_seconds_bucket{method="GET",status="200",uri="/a",le="0.1"} 3
http_server_requests_seconds_count{method="GET",status="200",uri="/a"} 3
http_server_requests_seconds_sum{method="GET",status="200",uri="/a"} 0.5
http_server_requests_seconds_count{method="GET",status="500",uri="/{id}, \"b\""} 1
http_server_requests_seconds_sum{method="GET",status="500",uri="/{id}, \"b\""} 1.5
# TYPE http_server_requests_seconds_max gauge
http_server_requests_seconds_max{method="GET",status="200",uri="/a"} 0.2
http_server_requests_seconds_max{method="GET",status="500",uri="/{id}, \"b\""} 1.5
# TYPE http_server_requests_active_seconds summary
http_server_requests_active_seconds_count{method="GET"} 7
# HELP jvm_memory_used_bytes The amount of used memory
# TYPE jvm_memory_used_bytes gauge
jvm_memory_used_bytes{area="heap",id="Eden"} 4.0E7
jvm_memory_used_bytes{area="heap",id="Old"} 2.0E7
jvm_memory_used_bytes{area="nonheap",id="Metaspace"} 1.0E7
# TYPE cache_gets_total counter
cache_gets_total{cache_manager="redis",result="hit"} 5.0
# TYPE broken gauge
broken NaN
"#;

    #[test]
    fn lists_the_names_micrometer_knows() {
        assert_eq!(
            names(TEXT),
            json!({ "names": [
                "broken",
                "cache.gets",
                "hikaricp.connections",
                "http.server.requests",
                "http.server.requests.active",
                "jvm.memory.used"
            ] })
        );
    }

    #[test]
    fn adds_the_values_with_the_same_tags() {
        assert_eq!(
            metric(TEXT, "jvm.memory.used", &[("tag", "area:heap")]).unwrap(),
            json!({
                "name": "jvm.memory.used",
                "description": "The amount of used memory",
                "baseUnit": "bytes",
                "measurements": [{ "statistic": "VALUE", "value": 6.0E7 }],
                "availableTags": [{ "tag": "id", "values": ["Eden", "Old"] }]
            })
        );
    }

    #[test]
    fn reads_timers_with_their_maximum() {
        let requests = metric(TEXT, "http.server.requests", &[]).unwrap();
        assert_eq!(
            requests["measurements"],
            json!([
                { "statistic": "COUNT", "value": 4.0 },
                { "statistic": "TOTAL_TIME", "value": 2.0 },
                { "statistic": "MAX", "value": 1.5 }
            ])
        );
        assert_eq!(
            requests["availableTags"][2],
            json!({ "tag": "uri", "values": ["/a", "/{id}, \"b\""] })
        );
        let failed = metric(TEXT, "http.server.requests", &[("tag", "status:500")]).unwrap();
        assert_eq!(failed["measurements"][0]["value"], 1.0);
    }

    #[test]
    fn finds_tags_and_names_written_with_dots_or_underscores() {
        let gets = metric(TEXT, "cache.gets", &[("tag", "cache.manager:redis")]).unwrap();
        assert_eq!(
            gets["measurements"],
            json!([{ "statistic": "COUNT", "value": 5.0 }])
        );
        assert!(metric(TEXT, "jvm_memory_used_bytes", &[]).is_some());
        assert!(metric(TEXT, "hikaricp.connections", &[]).is_some());
    }

    #[test]
    fn has_no_answer_for_unknown_metrics_and_tags() {
        assert_eq!(metric(TEXT, "jvm.memory", &[]), None);
        assert_eq!(metric(TEXT, "jvm.memory.used", &[("tag", "area:x")]), None);
        assert_eq!(metric(TEXT, "broken", &[]), None);
    }
}
