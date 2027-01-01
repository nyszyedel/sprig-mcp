use serde_json::Value;

use crate::{actuator::Actuator, metrics};

const NONE: &str = "The application has no metrics about threads. Tomcat needs server.tomcat.mbeanregistry.enabled=true, the pools of @Async and @Scheduled need Micrometer, which spring-boot-starter-actuator brings. Virtual threads have no pool.";
/// What a queue without a limit reports as its free places.
const UNLIMITED: f64 = i32::MAX as f64 / 2.0;

#[derive(Debug, Default, PartialEq)]
struct Pool {
    active: f64,
    size: f64,
    core: f64,
    max: f64,
    queued: f64,
    remaining: f64,
    completed: f64,
}

/// Load of the web server's threads and of each executor.
pub async fn report(actuator: &Actuator) -> Result<String, String> {
    let (web, executors) = tokio::join!(web_server(actuator), executors(actuator));
    let mut lines: Vec<String> = web.into_iter().collect();
    for (name, pool) in executors? {
        lines.push(describe(&name, &pool));
        lines.extend(advice(&pool).map(|advice| format!("  {advice}")));
    }
    if lines.is_empty() {
        return Ok(NONE.to_owned());
    }
    Ok(lines.join("\n"))
}

async fn web_server(actuator: &Actuator) -> Option<String> {
    for (server, current) in [
        ("tomcat", "tomcat.threads.current"),
        ("jetty", "jetty.threads.current"),
    ] {
        let busy = format!("{server}.threads.busy");
        let max = format!("{server}.threads.config.max");
        let (busy, current, max) = tokio::join!(
            value(actuator, &busy, None),
            value(actuator, current, None),
            value(actuator, &max, None),
        );
        if let (Ok(Some(busy)), Ok(Some(max))) = (busy, max) {
            let current = current.ok().flatten().unwrap_or_default();
            return Some(format!(
                "{server} (requests): {busy} of at most {max} threads busy, {current} started"
            ));
        }
    }
    None
}

async fn executors(actuator: &Actuator) -> Result<Vec<(String, Pool)>, String> {
    let active = match metric(actuator, "executor.active", None).await? {
        Some(active) => active,
        None => return Ok(Vec::new()),
    };
    let mut pools = Vec::new();
    for name in metrics::tag_values(&active, "name") {
        let get = async |metric: &str| {
            value(actuator, &format!("executor.{metric}"), Some(&name))
                .await
                .map(Option::unwrap_or_default)
        };
        let (active, size, core, max, queued, remaining, completed) = tokio::try_join!(
            get("active"),
            get("pool.size"),
            get("pool.core"),
            get("pool.max"),
            get("queued"),
            get("queue.remaining"),
            get("completed"),
        )?;
        let pool = Pool {
            active,
            size,
            core,
            max,
            queued,
            remaining,
            completed,
        };
        pools.push((name, pool));
    }
    Ok(pools)
}

fn describe(name: &str, pool: &Pool) -> String {
    let limit = match pool.max {
        max if max <= pool.core => String::new(),
        max if max >= UNLIMITED => ", grows without limit".to_owned(),
        max => format!(", grows to {max}"),
    };
    let space = match pool.remaining {
        remaining if remaining >= UNLIMITED => "no limit".to_owned(),
        0.0 => "queue full".to_owned(),
        remaining => format!("space for {remaining} more"),
    };
    format!(
        "{name}: {} of {} threads busy{limit}, tasks queued: {} ({space}), completed: {}",
        pool.active, pool.size, pool.queued, pool.completed
    )
}

/// A pool only starts more threads than its core size once the queue is full, which an unlimited queue never is.
fn advice(pool: &Pool) -> Option<&'static str> {
    if pool.queued == 0.0 || pool.active < pool.core {
        return None;
    }
    if pool.remaining == 0.0 && pool.active >= pool.max {
        return Some(
            "Full: further tasks are rejected or run in the thread that submits them, as its rejection policy says.",
        );
    }
    if pool.remaining >= UNLIMITED && pool.max > pool.core {
        return Some(
            "Tasks wait although the pool may grow: it only does once its queue is full, and this one has no limit. Set a queue capacity or a larger core size.",
        );
    }
    Some("All threads are busy and tasks wait, see thread_dump for what the threads do.")
}

async fn value(actuator: &Actuator, name: &str, pool: Option<&str>) -> Result<Option<f64>, String> {
    let metric = metric(actuator, name, pool).await?;
    Ok(metric.and_then(|metric| metric["measurements"][0]["value"].as_f64()))
}

/// Nothing if the application does not have this metric.
async fn metric(
    actuator: &Actuator,
    name: &str,
    pool: Option<&str>,
) -> Result<Option<Value>, String> {
    let tag = pool.map(|pool| format!("name:{pool}"));
    let tags: Vec<(&str, &str)> = tag.iter().map(|tag| ("tag", tag.as_str())).collect();
    match actuator.get_with("metrics", &[name], &tags).await {
        Ok(metric) => Ok(Some(metric)),
        Err(error) => {
            let error = format!("{error:#}");
            if error.contains("returned 404") || error.contains("no metric") {
                return Ok(None);
            }
            Err(error)
        }
    }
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

    async fn report_of(server: &MockServer) -> Result<String, String> {
        let url = format!("{}/actuator", server.uri());
        report(&Actuator::new(&url, Auth::None).unwrap()).await
    }

    async fn has(server: &MockServer, metrics: &[(&str, f64)]) {
        for (name, value) in metrics {
            let body = json!({
                "measurements": [{ "statistic": "VALUE", "value": value }],
                "availableTags": [{ "tag": "name", "values": ["mail"] }]
            });
            Mock::given(path(format!("/actuator/metrics/{name}")))
                .respond_with(ResponseTemplate::new(200).set_body_json(body))
                .mount(server)
                .await;
        }
    }

    #[tokio::test]
    async fn shows_the_web_server_and_each_executor() {
        let server = MockServer::start().await;
        has(
            &server,
            &[
                ("tomcat.threads.busy", 3.0),
                ("tomcat.threads.current", 10.0),
                ("tomcat.threads.config.max", 200.0),
                ("executor.active", 2.0),
                ("executor.pool.size", 2.0),
                ("executor.pool.core", 2.0),
                ("executor.pool.max", 4.0),
                ("executor.queued", 7.0),
                ("executor.queue.remaining", 93.0),
                ("executor.completed", 1200.0),
            ],
        )
        .await;
        assert_eq!(
            report_of(&server).await.unwrap(),
            "tomcat (requests): 3 of at most 200 threads busy, 10 started\n\
             mail: 2 of 2 threads busy, grows to 4, tasks queued: 7 (space for 93 more), completed: 1200\n  \
             All threads are busy and tasks wait, see thread_dump for what the threads do."
        );
    }

    #[tokio::test]
    async fn asks_for_the_values_of_one_executor() {
        let server = MockServer::start().await;
        has(&server, &[("executor.active", 1.0)]).await;
        Mock::given(path("/actuator/metrics/executor.queued"))
            .and(query_param("tag", "name:mail"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({ "measurements": [{ "value": 5.0 }] })),
            )
            .expect(1)
            .mount(&server)
            .await;
        assert!(
            report_of(&server)
                .await
                .unwrap()
                .contains("tasks queued: 5")
        );
    }

    #[tokio::test]
    async fn tells_when_there_are_no_metrics() {
        assert_eq!(
            report_of(&MockServer::start().await).await,
            Ok(NONE.to_owned())
        );
    }

    #[tokio::test]
    async fn passes_on_other_errors() {
        let server = MockServer::start().await;
        Mock::given(path("/actuator/metrics/executor.active"))
            .respond_with(ResponseTemplate::new(401))
            .mount(&server)
            .await;
        assert!(report_of(&server).await.is_err());
    }

    fn busy() -> Pool {
        Pool {
            active: 8.0,
            size: 8.0,
            core: 8.0,
            max: 8.0,
            queued: 5.0,
            remaining: 10.0,
            completed: 1.0,
        }
    }

    #[test]
    fn explains_why_a_pool_does_not_grow() {
        let endless = Pool {
            max: i32::MAX.into(),
            remaining: f64::from(i32::MAX) - 5.0,
            ..busy()
        };
        assert!(advice(&endless).unwrap().starts_with("Tasks wait although"));
        assert_eq!(
            describe("applicationTaskExecutor", &endless),
            "applicationTaskExecutor: 8 of 8 threads busy, grows without limit, tasks queued: 5 (no limit), completed: 1"
        );
    }

    #[test]
    fn tells_a_full_pool_from_a_busy_one() {
        let full = Pool {
            remaining: 0.0,
            ..busy()
        };
        assert!(advice(&full).unwrap().starts_with("Full"));
        assert_eq!(
            describe("mail", &full),
            "mail: 8 of 8 threads busy, tasks queued: 5 (queue full), completed: 1"
        );
        assert!(advice(&busy()).unwrap().starts_with("All threads are busy"));
    }

    #[test]
    fn has_no_advice_for_tasks_that_are_not_due_yet() {
        let scheduler = Pool {
            active: 0.0,
            ..busy()
        };
        assert_eq!(advice(&scheduler), None);
        let idle = Pool {
            queued: 0.0,
            ..busy()
        };
        assert_eq!(advice(&idle), None);
    }
}
