use serde_json::Value;

use crate::actuator::Actuator;

const LIMIT: usize = 20;

/// Quartz jobs whose name, group or class contains the query, with the triggers that start them.
pub async fn jobs(actuator: &Actuator, query: Option<&str>) -> Result<String, String> {
    let get = async |path: &[&str]| {
        actuator
            .get_with("quartz", path, &[])
            .await
            .map_err(|error| format!("{error:#}"))
    };
    let needle = query.unwrap_or_default().to_lowercase();
    let overview = get(&[]).await?;
    let mut names = Vec::new();
    for group in texts(&overview["jobs"]["groups"]) {
        let jobs = get(&["jobs", group]).await?;
        for (name, job) in jobs["jobs"].as_object().into_iter().flatten() {
            let class = job["className"].as_str().unwrap_or_default();
            let text = format!("{group}.{name} {class}").to_lowercase();
            if text.contains(&needle) {
                names.push((group.to_owned(), name.clone()));
            }
        }
    }
    if names.is_empty() {
        return Ok(match query {
            Some(query) => format!("No Quartz job contains '{query}'."),
            None => "Quartz has no jobs.".to_owned(),
        });
    }
    let mut lines = Vec::new();
    for (group, name) in names.iter().take(LIMIT) {
        let job = get(&["jobs", group, name]).await?;
        lines.push(describe(&job));
        let triggers = job["triggers"].as_array().map_or(&[][..], Vec::as_slice);
        if triggers.is_empty() {
            lines.push("  no trigger, only runs when the application starts it".to_owned());
        }
        for trigger in triggers {
            let path = [
                "triggers",
                trigger["group"].as_str().unwrap_or_default(),
                trigger["name"].as_str().unwrap_or_default(),
            ];
            lines.push(format!("  {}", describe_trigger(&get(&path).await?)));
        }
    }
    if names.len() > LIMIT {
        lines.push(format!(
            "... and {} more jobs. Use a more specific query.",
            names.len() - LIMIT
        ));
    }
    Ok(lines.join("\n"))
}

fn describe(job: &Value) -> String {
    let mut line = format!(
        "{}.{} ({})",
        text(&job["group"]),
        text(&job["name"]),
        text(&job["className"])
    );
    if let Some(description) = job["description"].as_str() {
        line.push_str(&format!(": {description}"));
    }
    line
}

fn describe_trigger(trigger: &Value) -> String {
    let mut line = format!("{}: {}", text(&trigger["name"]), schedule(trigger));
    for (label, field) in [
        ("next run", "nextFireTime"),
        ("last run", "previousFireTime"),
    ] {
        if let Some(time) = trigger[field].as_str() {
            line.push_str(&format!(", {label} {time}"));
        }
    }
    match trigger["state"].as_str() {
        Some("NORMAL") | None => {}
        Some(state) => line.push_str(&format!(", {state}")),
    }
    line
}

fn schedule(trigger: &Value) -> String {
    let kind = text(&trigger["type"]);
    let details = &trigger[kind];
    let every = |details: &Value| match details["interval"].as_u64() {
        Some(0) | None => "once".to_owned(),
        Some(millis) if millis % 1000 == 0 => format!("every {} s", millis / 1000),
        Some(millis) => format!("every {millis} ms"),
    };
    match kind {
        "cron" => {
            let zone = details["timeZone"].as_str();
            format!(
                "cron {}{}",
                text(&details["expression"]),
                zone.map(|zone| format!(" ({zone})")).unwrap_or_default()
            )
        }
        "custom" => format!("custom trigger {}", text(&details["trigger"])),
        "dailyTimeInterval" => format!(
            "{} from {} to {}",
            every(details),
            text(&details["startTimeOfDay"]),
            text(&details["endTimeOfDay"])
        ),
        _ => every(details),
    }
}

fn texts(value: &Value) -> Vec<&str> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or("?")
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use wiremock::{Mock, MockServer, ResponseTemplate, matchers::path};

    use super::*;
    use crate::actuator::Auth;

    async fn scheduler() -> (MockServer, Actuator) {
        let server = MockServer::start().await;
        for (endpoint, body) in [
            ("quartz", json!({ "jobs": { "groups": ["sales"] } })),
            (
                "quartz/jobs/sales",
                json!({ "jobs": { "report": { "className": "com.example.ReportJob" }, "manual": { "className": "com.example.ManualJob" } } }),
            ),
            (
                "quartz/jobs/sales/report",
                json!({
                    "group": "sales", "name": "report", "className": "com.example.ReportJob", "description": "Daily report",
                    "triggers": [{ "group": "sales", "name": "nightly" }]
                }),
            ),
            (
                "quartz/jobs/sales/manual",
                json!({ "group": "sales", "name": "manual", "className": "com.example.ManualJob", "triggers": [] }),
            ),
            (
                "quartz/triggers/sales/nightly",
                json!({
                    "name": "nightly", "type": "cron", "state": "PAUSED", "nextFireTime": "2026-12-25T01:00:00.000Z",
                    "cron": { "expression": "0 0 2 * * ?", "timeZone": "Europe/Vienna" }
                }),
            ),
        ] {
            Mock::given(path(format!("/actuator/{endpoint}")))
                .respond_with(ResponseTemplate::new(200).set_body_json(body))
                .mount(&server)
                .await;
        }
        let actuator = Actuator::new(&format!("{}/actuator", server.uri()), Auth::None).unwrap();
        (server, actuator)
    }

    #[tokio::test]
    async fn lists_jobs_with_their_triggers() {
        let (_server, actuator) = scheduler().await;
        assert_eq!(
            jobs(&actuator, None).await.unwrap(),
            "sales.manual (com.example.ManualJob)\n  \
             no trigger, only runs when the application starts it\n\
             sales.report (com.example.ReportJob): Daily report\n  \
             nightly: cron 0 0 2 * * ? (Europe/Vienna), next run 2026-12-25T01:00:00.000Z, PAUSED"
        );
    }

    #[tokio::test]
    async fn filters_jobs() {
        let (_server, actuator) = scheduler().await;
        let report = jobs(&actuator, Some("ReportJob")).await.unwrap();
        assert!(report.starts_with("sales.report") && !report.contains("manual"));
        assert_eq!(
            jobs(&actuator, Some("invoice")).await.unwrap(),
            "No Quartz job contains 'invoice'."
        );
    }

    #[test]
    fn describes_simple_and_daily_triggers() {
        assert_eq!(
            schedule(&json!({ "type": "simple", "simple": { "interval": 90000 } })),
            "every 90 s"
        );
        assert_eq!(
            schedule(&json!({ "type": "simple", "simple": { "interval": 0 } })),
            "once"
        );
        let daily = json!({ "type": "dailyTimeInterval", "dailyTimeInterval": {
            "interval": 1500, "startTimeOfDay": "09:00:00", "endTimeOfDay": "18:00:00"
        } });
        assert_eq!(schedule(&daily), "every 1500 ms from 09:00:00 to 18:00:00");
    }
}
