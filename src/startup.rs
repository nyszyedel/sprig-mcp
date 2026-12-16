use std::collections::HashMap;

use serde_json::Value;

use crate::duration::millis;

const LIMIT: usize = 20;

struct Step {
    text: String,
    total: u64,
    own: u64,
}

pub fn summarize(startup: &Value) -> String {
    let mut steps = steps(&startup["timeline"]["events"]);
    let total = steps.len();
    steps.sort_by_key(|step| std::cmp::Reverse(step.own));
    let mut lines = vec![format!(
        "Slowest of {total} startup steps by their own time, without nested steps:"
    )];
    lines.extend(
        steps
            .iter()
            .take(LIMIT)
            .map(|step| format!("{} ms {}{}", step.own, step.text, nested(step))),
    );
    lines.join("\n")
}

fn nested(step: &Step) -> String {
    if step.total > step.own {
        format!(" ({} ms with nested steps)", step.total)
    } else {
        String::new()
    }
}

fn steps(events: &Value) -> Vec<Step> {
    let events = events.as_array().map(Vec::as_slice).unwrap_or_default();
    let mut nested: HashMap<u64, u64> = HashMap::new();
    for event in events {
        if let Some(parent) = event["startupStep"]["parentId"].as_u64() {
            *nested.entry(parent).or_default() += duration(event);
        }
    }
    events
        .iter()
        .map(|event| {
            let total = duration(event);
            let children = event["startupStep"]["id"]
                .as_u64()
                .and_then(|id| nested.get(&id))
                .copied()
                .unwrap_or_default();
            Step {
                text: describe(&event["startupStep"]),
                total,
                own: total.saturating_sub(children),
            }
        })
        .collect()
}

fn duration(event: &Value) -> u64 {
    event["duration"]
        .as_str()
        .and_then(millis)
        .unwrap_or_default()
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
            "Slowest of 3 startup steps by their own time, without nested steps:\n\
             1300 ms spring.beans.instantiate beanName=entityManagerFactory (1500 ms with nested steps)\n\
             300 ms spring.context.refresh (1800 ms with nested steps)\n\
             200 ms spring.beans.instantiate beanName=dataSource"
        );
    }
}
