use serde_json::Value;

pub fn summarize(tasks: &Value, query: Option<&str>) -> String {
    let needle = query.unwrap_or_default().to_lowercase();
    let mut lines: Vec<String> = Vec::new();
    for (kind, task) in all(tasks) {
        let target = task["runnable"]["target"].as_str().unwrap_or("?");
        if !target.to_lowercase().contains(&needle) {
            continue;
        }
        lines.push(format!("{target}: {}", schedule(kind, task)));
    }
    if lines.is_empty() {
        return match query {
            Some(query) => format!("No scheduled task contains '{query}'."),
            None => "The application has no scheduled tasks.".to_owned(),
        };
    }
    lines.join("\n")
}

fn all(tasks: &Value) -> impl Iterator<Item = (&str, &Value)> {
    ["cron", "fixedDelay", "fixedRate", "custom"]
        .into_iter()
        .flat_map(move |kind| {
            tasks[kind]
                .as_array()
                .into_iter()
                .flatten()
                .map(move |task| (kind, task))
        })
}

fn schedule(kind: &str, task: &Value) -> String {
    match kind {
        "cron" => format!("cron {}", task["expression"].as_str().unwrap_or("?")),
        "custom" => format!("custom trigger {}", task["trigger"].as_str().unwrap_or("?")),
        _ => {
            let every = if kind == "fixedRate" {
                "every"
            } else {
                "with a delay of"
            };
            let mut text = format!("{every} {}", millis(&task["interval"]));
            if task["initialDelay"].as_u64().is_some_and(|delay| delay > 0) {
                text.push_str(&format!(
                    " after an initial delay of {}",
                    millis(&task["initialDelay"])
                ));
            }
            text
        }
    }
}

fn millis(value: &Value) -> String {
    match value.as_u64() {
        Some(ms) if ms % 1000 == 0 => format!("{} s", ms / 1000),
        Some(ms) => format!("{ms} ms"),
        None => "?".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn tasks() -> Value {
        json!({
            "cron": [{
                "runnable": { "target": "com.example.Reports.nightly" },
                "expression": "0 0 2 * * *"
            }],
            "fixedDelay": [{
                "runnable": { "target": "com.example.Outbox.publish" },
                "initialDelay": 0,
                "interval": 500
            }],
            "fixedRate": [{
                "runnable": { "target": "com.example.Cache.refresh" },
                "initialDelay": 10000,
                "interval": 60000
            }],
            "custom": [{
                "runnable": { "target": "com.example.Sync.run" },
                "trigger": "com.example.BusinessHoursTrigger@1f2e3d"
            }]
        })
    }

    #[test]
    fn describes_every_kind_of_schedule() {
        assert_eq!(
            summarize(&tasks(), None),
            "com.example.Reports.nightly: cron 0 0 2 * * *\n\
             com.example.Outbox.publish: with a delay of 500 ms\n\
             com.example.Cache.refresh: every 60 s after an initial delay of 10 s\n\
             com.example.Sync.run: custom trigger com.example.BusinessHoursTrigger@1f2e3d"
        );
    }

    #[test]
    fn filters_by_target() {
        assert_eq!(
            summarize(&tasks(), Some("reports")),
            "com.example.Reports.nightly: cron 0 0 2 * * *"
        );
        assert_eq!(
            summarize(&tasks(), Some("billing")),
            "No scheduled task contains 'billing'."
        );
    }

    #[test]
    fn reports_an_application_without_tasks() {
        assert_eq!(
            summarize(
                &json!({ "cron": [], "fixedDelay": [], "fixedRate": [], "custom": [] }),
                None
            ),
            "The application has no scheduled tasks."
        );
    }
}
