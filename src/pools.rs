use serde_json::Value;

use crate::{actuator::Actuator, duration, metrics};

const NONE: &str = "The application has no metrics about database connections. They need a HikariCP pool and Micrometer, which spring-boot-starter-actuator brings.";

/// Load of each HikariCP pool and how long its connections are held.
pub async fn report(actuator: &Actuator) -> Result<String, String> {
    let all = match metric(actuator, "hikaricp.connections.max", &[]).await {
        Err(error) if error.contains("returned 404") || error.contains("no metric") => {
            return Ok(NONE.to_owned());
        }
        all => all?,
    };
    let mut lines = Vec::new();
    for pool in metrics::tag_values(&all, "pool") {
        let tag = format!("pool:{pool}");
        let tags = [("tag", tag.as_str())];
        let value = async |name: &str| {
            metric(actuator, &format!("hikaricp.connections.{name}"), &tags)
                .await
                .unwrap_or_default()
        };
        let (max, active, idle, pending, timeout, usage, acquire) = tokio::join!(
            value("max"),
            value("active"),
            value("idle"),
            value("pending"),
            value("timeout"),
            value("usage"),
            value("acquire"),
        );
        let first = |metric: &Value| metric["measurements"][0]["value"].as_f64();
        let count = |metric: &Value| first(metric).unwrap_or_default();
        lines.push(format!(
            "{pool}: {} of {} connections in use, {} idle, {} threads waiting, {} timeouts since the start",
            count(&active),
            count(&max),
            count(&idle),
            count(&pending),
            count(&timeout),
        ));
        lines.extend(times("held for", &usage));
        lines.extend(times("threads waited for one", &acquire));
        if count(&pending) > 0.0 {
            lines.push("  All connections are taken. If they are held long, look for slow queries or remote calls inside a transaction with thread_dump and slow_endpoints, before the pool gets larger.".to_owned());
        }
    }
    Ok(lines.join("\n"))
}

/// Mean and maximum of a timer, or nothing if it never measured.
fn times(what: &str, timer: &Value) -> Option<String> {
    let count = metrics::value(timer, "COUNT").filter(|count| *count > 0.0)?;
    let mean = metrics::value(timer, "TOTAL_TIME")? / count;
    let max = metrics::value(timer, "MAX").unwrap_or_default();
    Some(format!(
        "  {what} {} on average, recently at most {}",
        duration::of_seconds(mean),
        duration::of_seconds(max)
    ))
}

async fn metric(actuator: &Actuator, name: &str, tags: &[(&str, &str)]) -> Result<Value, String> {
    actuator
        .get_with("metrics", &[name], tags)
        .await
        .map_err(|error| format!("{error:#}"))
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{path, query_param},
    };

    use super::*;
    use crate::actuator::Auth;

    async fn report_of(server: &MockServer) -> String {
        let url = format!("{}/actuator", server.uri());
        report(&Actuator::new(&url, Auth::None).unwrap())
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn shows_the_load_of_each_pool() {
        let server = MockServer::start().await;
        let gauge = |value: f64| json!({ "measurements": [{ "statistic": "VALUE", "value": value }], "availableTags": [{ "tag": "pool", "values": ["orders"] }] });
        for (name, value) in [
            ("max", 10.0),
            ("active", 10.0),
            ("idle", 0.0),
            ("pending", 3.0),
        ] {
            Mock::given(path(format!(
                "/actuator/metrics/hikaricp.connections.{name}"
            )))
            .respond_with(ResponseTemplate::new(200).set_body_json(gauge(value)))
            .mount(&server)
            .await;
        }
        let timer = json!({ "measurements": [
            { "statistic": "COUNT", "value": 4.0 },
            { "statistic": "TOTAL_TIME", "value": 6.0 },
            { "statistic": "MAX", "value": 2.5 }
        ] });
        Mock::given(path("/actuator/metrics/hikaricp.connections.usage"))
            .and(query_param("tag", "pool:orders"))
            .respond_with(ResponseTemplate::new(200).set_body_json(timer))
            .mount(&server)
            .await;
        let report = report_of(&server).await;
        assert!(report.starts_with(
            "orders: 10 of 10 connections in use, 0 idle, 3 threads waiting, 0 timeouts since the start\n  \
             held for 1.5 s on average, recently at most 2.5 s\n  All connections are taken."
        ), "{report}");
    }

    #[tokio::test]
    async fn tells_when_there_is_no_pool() {
        assert_eq!(report_of(&MockServer::start().await).await, NONE);
    }
}
