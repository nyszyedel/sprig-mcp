use std::collections::BTreeMap;

use reqwest::Url;
use serde_json::Value;

use crate::duration::millis;

const LIMIT: usize = 30;
const PROBLEMS: usize = 10;
/// Parts of parameter names whose values do not go to the agent, compared without separators.
const SECRETS: [&str; 9] = [
    "apikey",
    "auth",
    "code",
    "credential",
    "jwt",
    "password",
    "secret",
    "signature",
    "token",
];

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

fn target(exchange: &Value) -> String {
    let uri = exchange["request"]["uri"].as_str().unwrap_or("?");
    match Url::parse(uri) {
        Ok(url) => match url.query() {
            Some(query) => format!("{}?{}", url.path(), masked(query)),
            None => url.path().to_owned(),
        },
        Err(_) => uri.to_owned(),
    }
}

fn masked(query: &str) -> String {
    query
        .split('&')
        .map(|parameter| match parameter.split_once('=') {
            Some((name, _)) if is_secret(name) => format!("{name}=***"),
            _ => parameter.to_owned(),
        })
        .collect::<Vec<_>>()
        .join("&")
}

fn is_secret(name: &str) -> bool {
    let name = name.to_lowercase().replace(['-', '_', '.'], "");
    SECRETS.iter().any(|secret| name.contains(secret))
}

fn line(exchange: &Value) -> String {
    let mut text = format!(
        "{} {} {} -> {}",
        exchange["timestamp"].as_str().unwrap_or("?"),
        exchange["request"]["method"].as_str().unwrap_or("?"),
        target(exchange),
        exchange["response"]["status"]
    );
    if let Some(millis) = exchange["timeTaken"].as_str().and_then(millis) {
        text.push_str(&format!(" in {millis} ms"));
    }
    text
}

/// Requests that failed with a server error, the most frequent first.
pub fn problems(exchanges: &Value) -> Vec<String> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for exchange in exchanges["exchanges"].as_array().into_iter().flatten() {
        let status = exchange["response"]["status"].as_u64().unwrap_or_default();
        if status >= 500 {
            let target = target(exchange);
            let path = target.split('?').next().unwrap_or_default();
            let method = exchange["request"]["method"].as_str().unwrap_or("?");
            *counts
                .entry(format!("{method} {path} failed with {status}"))
                .or_default() += 1;
        }
    }
    let mut counts: Vec<(String, usize)> = counts.into_iter().collect();
    counts.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    counts
        .into_iter()
        .take(PROBLEMS)
        .map(|(request, count)| match count {
            1 => request,
            _ => format!("{request}, {count} times"),
        })
        .collect()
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
    fn counts_server_errors_per_path() {
        let exchange = |uri: &str, status: u16| json!({ "request": { "method": "GET", "uri": uri }, "response": { "status": status } });
        let exchanges = json!({ "exchanges": [
            exchange("http://localhost/a", 500),
            exchange("http://localhost/orders?id=1", 503),
            exchange("http://localhost/orders?id=2", 503),
            exchange("http://localhost/missing", 404)
        ] });
        assert_eq!(
            problems(&exchanges),
            [
                "GET /orders failed with 503, 2 times",
                "GET /a failed with 500"
            ]
        );
    }

    #[test]
    fn hides_secrets_in_the_query() {
        assert_eq!(
            masked("page=2&access_token=abc&X-Amz-Signature=def&api-key=ghi&flag&sort=name"),
            "page=2&access_token=***&X-Amz-Signature=***&api-key=***&flag&sort=name"
        );
    }
}
