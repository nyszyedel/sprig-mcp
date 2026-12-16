use serde_json::Value;

use crate::duration::millis;

const LIMIT: usize = 20;

struct Step {
    text: String,
    millis: u64,
}

pub fn summarize(startup: &Value) -> String {
    let mut steps = steps(&startup["timeline"]["events"]);
    let total = steps.len();
    steps.sort_by_key(|step| std::cmp::Reverse(step.millis));
    let mut lines = vec![format!("Slowest of {total} startup steps:")];
    lines.extend(
        steps
            .iter()
            .take(LIMIT)
            .map(|step| format!("{} ms {}", step.millis, step.text)),
    );
    lines.join("\n")
}

fn steps(events: &Value) -> Vec<Step> {
    events
        .as_array()
        .into_iter()
        .flatten()
        .map(|event| Step {
            text: describe(&event["startupStep"]),
            millis: event["duration"].as_str().and_then(millis).unwrap_or(0),
        })
        .collect()
}

fn describe(step: &Value) -> String {
    let mut text = step["name"].as_str().unwrap_or("?").to_owned();
    for tag in step["tags"].as_array().into_iter().flatten() {
        text.push_str(&format!(
            " {}={}",
            tag["key"].as_str().unwrap_or("?"),
            tag["value"].as_str().unwrap_or("?")
        ));
    }
    text
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn startup() -> Value {
        json!({ "springBootVersion": "4.0.0", "timeline": { "startTime": "2026-12-16T18:00:00Z", "events": [
            {
                "duration": "PT0.2S",
                "startupStep": { "name": "spring.beans.instantiate", "id": 3, "parentId": 2, "tags": [{ "key": "beanName", "value": "dataSource" }] }
            },
            {
                "duration": "PT1.5S",
                "startupStep": { "name": "spring.beans.instantiate", "id": 2, "parentId": 1, "tags": [{ "key": "beanName", "value": "entityManagerFactory" }] }
            },
            {
                "duration": "PT1.8S",
                "startupStep": { "name": "spring.context.refresh", "id": 1, "parentId": 0, "tags": [] }
            }
        ]}})
    }

    #[test]
    fn lists_the_slowest_steps_first() {
        assert_eq!(
            summarize(&startup()),
            "Slowest of 3 startup steps:\n\
             1800 ms spring.context.refresh\n\
             1500 ms spring.beans.instantiate beanName=entityManagerFactory\n\
             200 ms spring.beans.instantiate beanName=dataSource"
        );
    }
}
