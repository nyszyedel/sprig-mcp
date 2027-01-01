use std::{sync::Arc, time::Duration};

use anyhow::Result;
use tokio::{sync::Semaphore, task::JoinSet};

use crate::{actuator::Actuator, metrics};

const LIMIT: usize = 40;
const PARALLEL: usize = 8;

/// All requests to one endpoint since the start.
#[derive(Debug, PartialEq)]
struct Traffic {
    endpoint: String,
    count: f64,
    failed: f64,
    total_millis: f64,
    max_millis: Option<f64>,
}

/// Where the time goes: requests by endpoint from `http.server.requests` or `http.client.requests`.
pub async fn report(
    actuator: &Actuator,
    metric: &'static str,
    query: Option<&str>,
) -> Result<String> {
    Ok(match collect(actuator, metric, query).await? {
        Some((traffic, unread)) => with_unread(summarize(traffic), unread),
        None => format!("{metric} has no measurements yet."),
    })
}

/// The same for the requests of the next seconds only.
pub async fn watch(
    actuator: &Actuator,
    metric: &'static str,
    query: Option<&str>,
    time: Duration,
) -> Result<String> {
    let (before, _) = collect(actuator, metric, query).await?.unwrap_or_default();
    tokio::time::sleep(time).await;
    let (after, unread) = collect(actuator, metric, query).await?.unwrap_or_default();
    Ok(with_unread(
        summarize_change(&before, after, time.as_secs()),
        unread,
    ))
}

fn with_unread(mut summary: String, unread: usize) -> String {
    if unread > 0 {
        summary.push_str(&format!("\n{unread} endpoints could not be read."));
    }
    summary
}

/// The traffic of each endpoint and how many could not be read, or nothing if there is no such metric yet.
async fn collect(
    actuator: &Actuator,
    metric: &'static str,
    query: Option<&str>,
) -> Result<Option<(Vec<Traffic>, usize)>> {
    let all = match actuator.get_with("metrics", &[metric], &[]).await {
        Err(error) if error.to_string().contains("returned 404") => return Ok(None),
        result => result?,
    };
    let needle = query.unwrap_or_default().to_lowercase();
    let uris = metrics::tag_values(&all, "uri")
        .into_iter()
        .filter(|uri| uri.to_lowercase().contains(&needle))
        .filter(|uri| query.is_some() || !uri.starts_with("/actuator"));
    let slots = Arc::new(Semaphore::new(PARALLEL));
    let mut running = JoinSet::new();
    for uri in uris {
        let (actuator, slots) = (actuator.clone(), slots.clone());
        running.spawn(async move {
            let _slot = slots.acquire().await?;
            measure(&actuator, metric, &uri).await
        });
    }
    let mut traffic = Vec::new();
    let mut unread = 0;
    while let Some(result) = running.join_next().await {
        match result? {
            Ok(endpoints) => traffic.extend(endpoints),
            Err(_) => unread += 1,
        }
    }
    Ok(Some((traffic, unread)))
}

async fn measure(actuator: &Actuator, metric: &str, uri: &str) -> Result<Vec<Traffic>> {
    let uri_tag = format!("uri:{uri}");
    let read = async |tags: &[String]| {
        let tags: Vec<_> = tags.iter().map(|tag| ("tag", tag.as_str())).collect();
        actuator.get_with("metrics", &[metric], &tags).await
    };
    let all = read(std::slice::from_ref(&uri_tag)).await?;
    let mut traffic = Vec::new();
    for method in metrics::tag_values(&all, "method") {
        let tags = [uri_tag.clone(), format!("method:{method}")];
        let requests = read(&tags).await?;
        let mut failed = 0.0;
        for status in metrics::tag_values(&requests, "status") {
            if is_failure(&status) {
                let [uri, method] = tags.clone();
                let failures = read(&[uri, method, format!("status:{status}")]).await?;
                failed += metrics::value(&failures, "COUNT").unwrap_or_default();
            }
        }
        let clients = metrics::tag_values(&requests, "client.name").join(", ");
        let millis = |statistic| {
            let unit = if requests["baseUnit"] == "milliseconds" {
                1.0
            } else {
                1000.0
            };
            metrics::value(&requests, statistic).unwrap_or_default() * unit
        };
        traffic.push(Traffic {
            endpoint: match clients.as_str() {
                "" => format!("{method} {uri}"),
                _ => format!("{method} {uri} on {clients}"),
            },
            count: metrics::value(&requests, "COUNT").unwrap_or_default(),
            failed,
            total_millis: millis("TOTAL_TIME"),
            max_millis: Some(millis("MAX")),
        });
    }
    Ok(traffic)
}

/// Server errors, and requests of a client that got no response.
fn is_failure(status: &str) -> bool {
    status.starts_with('5') || ["IO_ERROR", "CLIENT_ERROR"].contains(&status)
}

fn summarize(traffic: Vec<Traffic>) -> String {
    let title = "Requests since the start, the endpoints that took most of the time first. The maximum covers only the last minutes:";
    list(title, traffic).unwrap_or_else(|| "No requests recorded for these endpoints.".to_owned())
}

/// Only what was added. The maximum is left out, because it also covers the minutes before.
fn summarize_change(before: &[Traffic], mut after: Vec<Traffic>, seconds: u64) -> String {
    for endpoint in &mut after {
        endpoint.max_millis = None;
        let earlier = before.iter().find(|old| old.endpoint == endpoint.endpoint);
        // After a restart of the application the numbers begin at zero again.
        if let Some(old) = earlier.filter(|old| old.count <= endpoint.count) {
            endpoint.count -= old.count;
            endpoint.failed -= old.failed;
            endpoint.total_millis -= old.total_millis;
        }
    }
    let title = format!(
        "Requests that ended within {seconds} s, the endpoints that took most of the time first:"
    );
    list(&title, after)
        .unwrap_or_else(|| format!("No request to these endpoints ended within {seconds} s."))
}

fn list(title: &str, mut traffic: Vec<Traffic>) -> Option<String> {
    traffic.retain(|endpoint| endpoint.count > 0.0);
    if traffic.is_empty() {
        return None;
    }
    traffic.sort_by(|left, right| {
        right
            .total_millis
            .total_cmp(&left.total_millis)
            .then_with(|| left.endpoint.cmp(&right.endpoint))
    });
    let total: f64 = traffic.iter().map(|endpoint| endpoint.total_millis).sum();
    let mut lines = vec![title.to_owned()];
    // Failing endpoints are shown even if they are fast.
    let shown =
        |(position, endpoint): &(usize, &Traffic)| *position < LIMIT || endpoint.failed > 0.0;
    let visible: Vec<_> = traffic.iter().enumerate().filter(shown).collect();
    lines.extend(visible.iter().map(|(_, endpoint)| line(endpoint, total)));
    if visible.len() < traffic.len() {
        lines.push(format!(
            "... and {} more. Use a query.",
            traffic.len() - visible.len()
        ));
    }
    Some(lines.join("\n"))
}

fn line(endpoint: &Traffic, total: f64) -> String {
    let share = if total > 0.0 {
        endpoint.total_millis / total * 100.0
    } else {
        0.0
    };
    let mut line = format!(
        "  {}: {} requests, mean {:.1} ms{}, {share:.0} % of the time",
        endpoint.endpoint,
        endpoint.count,
        endpoint.total_millis / endpoint.count,
        endpoint
            .max_millis
            .map(|max| format!(", max {max:.1} ms"))
            .unwrap_or_default()
    );
    if endpoint.failed > 0.0 {
        line.push_str(&format!(", {} FAILED", endpoint.failed));
    }
    line
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{method, path},
    };

    use super::*;
    use crate::actuator::Auth;

    fn traffic(endpoint: &str, count: f64, failed: f64, total_millis: f64) -> Traffic {
        Traffic {
            endpoint: endpoint.to_owned(),
            count,
            failed,
            total_millis,
            max_millis: Some(80.0),
        }
    }

    #[test]
    fn shows_where_the_time_goes() {
        assert_eq!(
            summarize(vec![
                traffic("GET /fast", 1000.0, 0.0, 1000.0),
                traffic("POST /slow", 10.0, 2.0, 3000.0),
                traffic("GET /unused", 0.0, 0.0, 0.0),
            ]),
            "Requests since the start, the endpoints that took most of the time first. The maximum covers only the last minutes:\n  \
             POST /slow: 10 requests, mean 300.0 ms, max 80.0 ms, 75 % of the time, 2 FAILED\n  \
             GET /fast: 1000 requests, mean 1.0 ms, max 80.0 ms, 25 % of the time"
        );
    }

    #[test]
    fn shows_only_the_requests_in_between() {
        let before = [
            traffic("GET /orders", 1000.0, 7.0, 1000.0),
            traffic("GET /idle", 5.0, 5.0, 10.0),
        ];
        let after = vec![
            traffic("GET /orders", 1010.0, 9.0, 3000.0),
            traffic("GET /idle", 5.0, 5.0, 10.0),
            traffic("GET /new", 1.0, 0.0, 0.0),
        ];
        assert_eq!(
            summarize_change(&before, after, 10),
            "Requests that ended within 10 s, the endpoints that took most of the time first:\n  \
             GET /orders: 10 requests, mean 200.0 ms, 100 % of the time, 2 FAILED\n  \
             GET /new: 1 requests, mean 0.0 ms, 0 % of the time"
        );
        assert_eq!(
            summarize_change(&before, Vec::new(), 10),
            "No request to these endpoints ended within 10 s."
        );
    }

    #[test]
    fn counts_from_zero_after_a_restart() {
        let before = [traffic("GET /orders", 1000.0, 0.0, 1000.0)];
        let after = vec![traffic("GET /orders", 3.0, 0.0, 30.0)];
        assert!(summarize_change(&before, after, 5).contains("3 requests, mean 10.0 ms"));
    }

    #[test]
    fn always_shows_failing_endpoints() {
        let mut many: Vec<Traffic> = (0..50)
            .map(|number| traffic(&format!("GET /{number}"), 1.0, 0.0, 10.0))
            .collect();
        many.push(traffic("GET /broken", 1.0, 1.0, 0.1));
        let summary = summarize(many);
        assert!(summary.contains("GET /broken: 1 requests"));
        assert!(summary.ends_with("... and 10 more. Use a query."));
    }

    /// Answers like the Actuator: one endpoint with two methods, the POST requests failed once.
    fn metric(request: &wiremock::Request) -> ResponseTemplate {
        let tags: Vec<String> = request
            .url
            .query_pairs()
            .map(|(_, value)| value.into_owned())
            .collect();
        let has = |tag: &str| tags.iter().any(|sent| sent == tag);
        let (count, total) = match (has("method:GET"), has("method:POST"), has("status:500")) {
            (true, _, _) => (4, 0.1),
            (_, true, false) => (2, 0.5),
            (_, true, true) => (1, 0.4),
            _ => (6, 0.6),
        };
        let statuses = if has("method:GET") {
            json!(["200", "404"])
        } else {
            json!(["200", "500"])
        };
        ResponseTemplate::new(200).set_body_json(json!({
            "name": "http.server.requests",
            "baseUnit": "seconds",
            "measurements": [
                { "statistic": "COUNT", "value": count },
                { "statistic": "TOTAL_TIME", "value": total },
                { "statistic": "MAX", "value": 0.05 }
            ],
            "availableTags": [
                { "tag": "uri", "values": ["/orders/{id}", "/actuator/health"] },
                { "tag": "method", "values": ["GET", "POST"] },
                { "tag": "status", "values": statuses }
            ]
        }))
    }

    #[tokio::test]
    async fn reads_every_endpoint_by_method() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/actuator/metrics/http.server.requests"))
            .respond_with(metric)
            .mount(&server)
            .await;
        let actuator = Actuator::new(&format!("{}/actuator", server.uri()), Auth::None).unwrap();

        let summary = report(&actuator, "http.server.requests", None)
            .await
            .unwrap();

        let lines: Vec<&str> = summary.lines().skip(1).collect();
        assert_eq!(
            lines,
            [
                "  POST /orders/{id}: 2 requests, mean 250.0 ms, max 50.0 ms, 83 % of the time, 1 FAILED",
                "  GET /orders/{id}: 4 requests, mean 25.0 ms, max 50.0 ms, 17 % of the time"
            ]
        );
        assert_eq!(
            report(&actuator, "http.client.requests", None)
                .await
                .unwrap(),
            "http.client.requests has no measurements yet."
        );
    }

    #[tokio::test]
    async fn does_not_take_a_404_in_the_url_for_a_missing_metric() {
        let actuator =
            Actuator::new("http://127.0.0.1:1/404", crate::actuator::Auth::None).unwrap();
        let error = report(&actuator, "http.server.requests", None)
            .await
            .unwrap_err();
        assert!(error.to_string().contains("cannot reach"), "{error}");
    }
}
