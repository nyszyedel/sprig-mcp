use serde_json::Value;

pub fn summarize(tasks: &Value, query: Option<&str>) -> String {
    let needle = query.unwrap_or_default().to_lowercase();
    let mut lines: Vec<String> = Vec::new();
    for (kind, task) in all(tasks) {
        let target = task["runnable"]["target"].as_str().unwrap_or("?");
        if !target.to_lowercase().contains(&needle) {
            continue;
        }
        let mut line = format!("{target}: {}", schedule(kind, task));
        if let Some(time) = task["nextExecution"]["time"].as_str() {
            line.push_str(&format!(", next run {time}"));
        } else if waits(tasks, task) {
            line.push_str(", due but waits for a free thread");
        }
        if let Some(last) = last_execution(&task["lastExecution"]) {
            line.push_str(&format!(", {last}"));
        }
        lines.push(line);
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

fn last_execution(last: &Value) -> Option<String> {
    let status = last["status"].as_str()?;
    let time = last["time"].as_str().unwrap_or("?");
    let mut text = format!("last run {time} {status}");
    if let Some(kind) = last["exception"]["type"].as_str() {
        text.push_str(&format!(
            " with {kind}: {}",
            last["exception"]["message"].as_str().unwrap_or_default()
        ));
    }
    Some(text)
}

fn millis(value: &Value) -> String {
    match value.as_u64() {
        Some(ms) if ms % 1000 == 0 => format!("{} s", ms / 1000),
        Some(ms) => format!("{ms} ms"),
        None => "?".to_owned(),
    }
}

fn is_running(task: &Value) -> bool {
    task["lastExecution"]["status"] == "STARTED"
}

/// Spring Boot names no next execution for a task that should have started already. Before version 3.4 it names none
/// at all, but then it does not tell that a task is running either.
fn waits(tasks: &Value, task: &Value) -> bool {
    !is_running(task)
        && task["nextExecution"].is_null()
        && all(tasks).any(|(_, other)| is_running(other))
}

fn target(task: &Value) -> &str {
    task["runnable"]["target"].as_str().unwrap_or("?")
}

fn waiting(tasks: &Value) -> Vec<&str> {
    all(tasks)
        .filter(|(_, task)| waits(tasks, task))
        .map(|(_, task)| target(task))
        .collect()
}

pub fn has_waiting(tasks: &Value) -> bool {
    !waiting(tasks).is_empty()
}

/// Tasks that wait in two answers, while the same run of another task occupies the thread.
pub fn starved(first: &Value, second: &Value) -> Option<String> {
    let before = waiting(first);
    let waiting: Vec<&str> = waiting(second)
        .into_iter()
        .filter(|name| before.contains(name))
        .collect();
    let running: Vec<String> = all(second)
        .filter(|(_, task)| is_running(task))
        .filter(|(_, task)| {
            all(first).any(|(_, earlier)| {
                target(earlier) == target(task) && earlier["lastExecution"] == task["lastExecution"]
            })
        })
        .map(|(_, task)| {
            let since = task["lastExecution"]["time"].as_str().unwrap_or("?");
            format!("{} (since {since})", target(task))
        })
        .collect();
    if waiting.is_empty() || running.is_empty() {
        return None;
    }
    Some(format!(
        "{} should run but {} for a thread that {} occupies. See thread_dump if it hangs. By default all @Scheduled methods share one thread, spring.task.scheduling.pool.size adds more",
        waiting.join(", "),
        if waiting.len() == 1 { "waits" } else { "wait" },
        running.join(", ")
    ))
}

/// Tasks whose last run failed.
pub fn problems(tasks: &Value) -> Vec<String> {
    all(tasks)
        .filter(|(_, task)| task["lastExecution"]["status"] == "ERROR")
        .map(|(_, task)| {
            format!(
                "{}: {}",
                task["runnable"]["target"].as_str().unwrap_or("?"),
                last_execution(&task["lastExecution"]).unwrap_or_default()
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn tasks() -> Value {
        json!({
            "cron": [{
                "runnable": { "target": "com.example.Reports.nightly" },
                "expression": "0 0 2 * * *",
                "nextExecution": { "time": "2026-12-13T01:00:00Z" }
            }],
            "fixedDelay": [{
                "runnable": { "target": "com.example.Outbox.publish" },
                "initialDelay": 0,
                "interval": 500,
                "lastExecution": {
                    "status": "ERROR",
                    "time": "2026-12-12T16:59:59Z",
                    "exception": { "type": "java.net.ConnectException", "message": "Connection refused" }
                }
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

    /// As Spring Boot 4.2 answers while one task hangs.
    fn blocked(since: &str) -> Value {
        json!({
            "cron": [{
                "runnable": { "target": "demo.Reports.cron" },
                "expression": "*/2 * * * * *",
                "lastExecution": { "status": "SUCCESS", "time": "2027-01-01T20:07:00Z" }
            }],
            "fixedDelay": [{
                "runnable": { "target": "demo.Sync.hang" },
                "initialDelay": 0,
                "interval": 5000,
                "lastExecution": { "status": "STARTED", "time": since }
            }]
        })
    }

    #[test]
    fn finds_tasks_that_wait_for_a_thread() {
        let tasks = blocked("2027-01-01T20:07:01Z");
        assert!(
            summarize(&tasks, Some("cron")).contains(", due but waits for a free thread, last run")
        );
        let problem = starved(&tasks, &tasks).unwrap();
        assert!(problem.starts_with("demo.Reports.cron should run but waits for a thread that demo.Sync.hang (since 2027-01-01T20:07:01Z) occupies."));
    }

    #[test]
    fn ignores_tasks_that_only_wait_for_a_moment() {
        let (first, second) = (
            blocked("2027-01-01T20:07:01Z"),
            blocked("2027-01-01T20:07:02Z"),
        );
        assert_eq!(starved(&first, &second), None);
        assert!(!has_waiting(&json!({ "cron": [{
            "runnable": { "target": "demo.Old.task" },
            "expression": "0 0 2 * * *"
        }] })));
    }

    #[test]
    fn describes_every_kind_of_schedule() {
        assert_eq!(
            summarize(&tasks(), None),
            "com.example.Reports.nightly: cron 0 0 2 * * *, next run 2026-12-13T01:00:00Z\n\
             com.example.Outbox.publish: with a delay of 500 ms, last run 2026-12-12T16:59:59Z ERROR with java.net.ConnectException: Connection refused\n\
             com.example.Cache.refresh: every 60 s after an initial delay of 10 s\n\
             com.example.Sync.run: custom trigger com.example.BusinessHoursTrigger@1f2e3d"
        );
    }

    #[test]
    fn filters_by_target() {
        assert_eq!(
            summarize(&tasks(), Some("reports")),
            "com.example.Reports.nightly: cron 0 0 2 * * *, next run 2026-12-13T01:00:00Z"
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

    #[test]
    fn finds_tasks_whose_last_run_failed() {
        let task = |target: &str, status: &str| {
            json!({ "runnable": { "target": target }, "lastExecution": {
                "status": status, "time": "10:00", "exception": { "type": "IllegalStateException", "message": "no" }
            } })
        };
        let tasks =
            json!({ "cron": [task("Report.run", "ERROR"), task("Cleanup.run", "SUCCESS")] });
        assert_eq!(
            problems(&tasks),
            ["Report.run: last run 10:00 ERROR with IllegalStateException: no"]
        );
    }
}
