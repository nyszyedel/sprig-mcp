use serde_json::Value;

use crate::{actuator::Actuator, metrics};

const LAG: &str = "kafka.consumer.fetch.manager.records.lag";
const CONSUMED: &str = "kafka.consumer.fetch.manager.records.consumed.rate";
const NONE: &str = "The application has no metrics about Kafka consumers. Spring Boot records them for the consumers of spring-kafka once they have fetched something.";

#[derive(Debug, PartialEq)]
struct Topic {
    name: String,
    partitions: usize,
    /// Records in the topic that the consumers have not read yet.
    lag: f64,
    /// Records per second, over the last 30 seconds.
    rate: f64,
}

/// How far the Kafka consumers of the application are behind, topic by topic.
pub async fn report(actuator: &Actuator, query: Option<&str>) -> Result<String, String> {
    let Some(mut topics) = topics(actuator).await? else {
        return Ok(NONE.to_owned());
    };
    let needle = query.unwrap_or_default().to_lowercase();
    topics.retain(|topic| topic.name.to_lowercase().contains(&needle));
    if topics.is_empty() {
        return Ok(format!(
            "No topic contains '{}'.",
            query.unwrap_or_default()
        ));
    }
    Ok(topics.iter().map(line).collect::<Vec<_>>().join("\n"))
}

/// Topics with waiting records that nobody reads.
pub async fn problems(actuator: &Actuator) -> Option<Vec<String>> {
    let topics = topics(actuator).await.ok()??;
    let stuck = topics
        .iter()
        .filter(|topic| topic.lag > 0.0 && topic.rate == 0.0);
    Some(
        stuck
            .map(|topic| {
                format!(
                    "{} records wait in {}, but the consumers have read none in the last 30 seconds, see exceptions and thread_dump",
                    topic.lag, topic.name
                )
            })
            .collect(),
    )
}

/// The topics with the most waiting records first, or nothing if the application has no consumers.
async fn topics(actuator: &Actuator) -> Result<Option<Vec<Topic>>, String> {
    let all = match actuator.get_with("metrics", &[LAG], &[]).await {
        Ok(all) => all,
        Err(error) if is_missing(&error) => return Ok(None),
        Err(error) => return Err(format!("{error:#}")),
    };
    let mut topics = Vec::new();
    for name in metrics::tag_values(&all, "topic") {
        let tag = format!("topic:{name}");
        let tags = [("tag", tag.as_str())];
        let (lag, rate) = tokio::join!(
            actuator.get_with("metrics", &[LAG], &tags),
            actuator.get_with("metrics", &[CONSUMED], &tags),
        );
        let lag = lag.map_err(|error| format!("{error:#}"))?;
        topics.push(Topic {
            partitions: metrics::tag_values(&lag, "partition").len(),
            lag: first(&lag),
            rate: rate.as_ref().map(first).unwrap_or_default(),
            name,
        });
    }
    topics.sort_by(|left, right| right.lag.total_cmp(&left.lag));
    Ok(Some(topics))
}

fn is_missing(error: &anyhow::Error) -> bool {
    let error = error.to_string();
    error.contains("returned 404") || error.contains("no metric")
}

fn line(topic: &Topic) -> String {
    let Topic {
        name,
        partitions,
        lag,
        rate,
    } = topic;
    let mut line = format!(
        "{name}: {lag} records behind in {partitions} partitions, {rate:.1} read per second"
    );
    if *lag > 0.0 && *rate > 0.0 {
        line.push_str(&format!(
            ", without new records it catches up in {:.0} s",
            (lag / rate).ceil()
        ));
    }
    line
}

/// Kafka reports NaN until it has measured something, which JSON turns into a string.
fn first(metric: &Value) -> f64 {
    metric["measurements"][0]["value"]
        .as_f64()
        .unwrap_or_default()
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

    fn actuator(server: &MockServer) -> Actuator {
        Actuator::new(&format!("{}/actuator", server.uri()), Auth::None).unwrap()
    }

    async fn topic(server: &MockServer, name: &str, lag: f64, rate: Value) {
        for (metric, value) in [(LAG, json!(lag)), (CONSUMED, rate)] {
            let body = json!({
                "measurements": [{ "statistic": "VALUE", "value": value }],
                "availableTags": [{ "tag": "partition", "values": ["0", "1"] }]
            });
            Mock::given(path(format!("/actuator/metrics/{metric}")))
                .and(query_param("tag", format!("topic:{name}")))
                .respond_with(ResponseTemplate::new(200).set_body_json(body))
                .with_priority(1)
                .mount(server)
                .await;
        }
    }

    async fn kafka() -> MockServer {
        let server = MockServer::start().await;
        let all = json!({ "measurements": [], "availableTags": [{ "tag": "topic", "values": ["orders", "mails", "audit"] }] });
        Mock::given(path(format!("/actuator/metrics/{LAG}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(all))
            .mount(&server)
            .await;
        topic(&server, "orders", 0.0, json!("NaN")).await;
        topic(&server, "mails", 120.0, json!(8.0)).await;
        topic(&server, "audit", 4000.0, json!(0.0)).await;
        server
    }

    #[tokio::test]
    async fn lists_the_topic_with_the_largest_lag_first() {
        let server = kafka().await;
        assert_eq!(
            report(&actuator(&server), None).await.unwrap(),
            "audit: 4000 records behind in 2 partitions, 0.0 read per second\n\
             mails: 120 records behind in 2 partitions, 8.0 read per second, without new records it catches up in 15 s\n\
             orders: 0 records behind in 2 partitions, 0.0 read per second"
        );
        assert_eq!(
            report(&actuator(&server), Some("bills")).await.unwrap(),
            "No topic contains 'bills'."
        );
    }

    #[tokio::test]
    async fn reports_only_consumers_that_stand_still() {
        let server = kafka().await;
        let problems = problems(&actuator(&server)).await.unwrap();
        assert_eq!(problems.len(), 1);
        assert!(problems[0].starts_with("4000 records wait in audit"));
    }

    #[tokio::test]
    async fn an_application_without_kafka_has_no_problem() {
        let server = MockServer::start().await;
        assert_eq!(problems(&actuator(&server)).await, None);
        assert_eq!(report(&actuator(&server), None).await.unwrap(), NONE);
    }
}
