use reqwest::Url;
use serde_json::Value;

const LIMIT: usize = 30;

pub fn summarize(exchanges: &Value, filter: Option<&str>, failed_only: bool) -> String {
    let needle = filter.unwrap_or_default().to_lowercase();
    let lines: Vec<String> = exchanges["exchanges"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|exchange| !failed_only || failed(exchange))
        .map(line)
        .filter(|line| line.to_lowercase().contains(&needle))
        .collect();
    if lines.is_empty() {
        let failed = if failed_only { "failed " } else { "" };
        return match filter {
            Some(filter) => format!("No recorded {failed}request contains '{filter}'."),
            None => format!("No {failed}requests recorded."),
        };
    }
    let total = lines.len();
    let mut shown: Vec<String> = lines.into_iter().take(LIMIT).collect();
    if total > LIMIT {
        shown.push(format!(
            "... and {} older requests. Use a filter to narrow them down.",
            total - LIMIT
        ));
    }
    shown.join("\n")
}

fn failed(exchange: &Value) -> bool {
    exchange["response"]["status"]
        .as_u64()
        .is_some_and(|status| status >= 400)
}

fn line(exchange: &Value) -> String {
    let request = &exchange["request"];
    let uri = request["uri"].as_str().unwrap_or("?");
    let target = match Url::parse(uri) {
        Ok(url) => match url.query() {
            Some(query) => format!("{}?{query}", url.path()),
            None => url.path().to_owned(),
        },
        Err(_) => uri.to_owned(),
    };
    let mut text = format!(
        "{} {} {target} -> {}",
        exchange["timestamp"].as_str().unwrap_or("?"),
        request["method"].as_str().unwrap_or("?"),
        exchange["response"]["status"]
    );
    if let Some(millis) = exchange["timeTaken"].as_str().and_then(millis) {
        text.push_str(&format!(" in {millis} ms"));
    }
    text
}

fn millis(duration: &str) -> Option<u64> {
    let mut rest = duration.strip_prefix("PT")?;
    let mut seconds = 0.0;
    for (unit, factor) in [('H', 3600.0), ('M', 60.0), ('S', 1.0)] {
        if let Some((value, tail)) = rest.split_once(unit) {
            seconds += value.parse::<f64>().ok()? * factor;
            rest = tail;
        }
    }
    rest.is_empty().then(|| (seconds * 1000.0).round() as u64)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn exchanges() -> Value {
        json!({ "exchanges": [
            {
                "timestamp": "2026-12-12T16:02:11Z",
                "request": { "uri": "http://localhost:8080/api/orders?page=2", "method": "GET", "headers": {} },
                "response": { "status": 500, "headers": {} },
                "timeTaken": "PT1.204S"
            },
            {
                "timestamp": "2026-12-12T16:01:58Z",
                "request": { "uri": "http://localhost:8080/api/customers/7", "method": "DELETE", "headers": {} },
                "response": { "status": 204, "headers": {} },
                "timeTaken": "PT0.018S"
            }
        ]})
    }

    #[test]
    fn lists_method_path_status_and_duration() {
        assert_eq!(
            summarize(&exchanges(), None, false),
            "2026-12-12T16:02:11Z GET /api/orders?page=2 -> 500 in 1204 ms\n\
             2026-12-12T16:01:58Z DELETE /api/customers/7 -> 204 in 18 ms"
        );
    }

    #[test]
    fn filters_by_any_part_of_the_line() {
        assert_eq!(
            summarize(&exchanges(), Some("delete"), false),
            "2026-12-12T16:01:58Z DELETE /api/customers/7 -> 204 in 18 ms"
        );
        assert_eq!(
            summarize(&exchanges(), Some("/api/invoices"), false),
            "No recorded request contains '/api/invoices'."
        );
    }

    #[test]
    fn shows_only_failed_requests() {
        assert_eq!(
            summarize(&exchanges(), None, true),
            "2026-12-12T16:02:11Z GET /api/orders?page=2 -> 500 in 1204 ms"
        );
        assert_eq!(
            summarize(&exchanges(), Some("customers"), true),
            "No recorded failed request contains 'customers'."
        );
    }

    #[test]
    fn converts_iso_durations() {
        assert_eq!(millis("PT0.023S"), Some(23));
        assert_eq!(millis("PT1M2.5S"), Some(62_500));
        assert_eq!(millis("PT1H"), Some(3_600_000));
        assert_eq!(millis("P1D"), None);
    }
}
