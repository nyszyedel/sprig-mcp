use std::collections::{BTreeSet, HashMap};

use serde_json::Value;

const LIMIT: usize = 30;

/// Equal events of one user.
struct Group<'a> {
    count: usize,
    last: &'a str,
    addresses: BTreeSet<&'a str>,
}

/// Logins and denied requests, equal events of a user counted as one, the latest first.
pub fn summarize(events: &Value, query: Option<&str>) -> String {
    let mut groups: HashMap<String, Group> = HashMap::new();
    for event in events["events"].as_array().into_iter().flatten() {
        let group = groups.entry(describe(event)).or_insert_with(|| Group {
            count: 0,
            last: "",
            addresses: BTreeSet::new(),
        });
        group.count += 1;
        group.last = group
            .last
            .max(event["timestamp"].as_str().unwrap_or_default());
        group
            .addresses
            .extend(event["data"]["details"]["remoteAddress"].as_str());
    }
    let mut groups: Vec<(String, Group)> = groups.into_iter().collect();
    groups.sort_by(|(left_event, left), (right_event, right)| {
        (right.last.cmp(left.last)).then_with(|| left_event.cmp(right_event))
    });
    let needle = query.unwrap_or_default().to_lowercase();
    let lines: Vec<String> = groups
        .iter()
        .map(|(event, group)| line(event, group))
        .filter(|line| line.to_lowercase().contains(&needle))
        .collect();
    if lines.is_empty() {
        return match query {
            Some(query) => format!("No audit event contains '{query}'."),
            None => "No audit events recorded.".to_owned(),
        };
    }
    let total = lines.len();
    let mut shown: Vec<String> = lines.into_iter().take(LIMIT).collect();
    if total > LIMIT {
        shown.push(format!(
            "... and {} older ones. Use a query to narrow them down.",
            total - LIMIT
        ));
    }
    shown.join("\n")
}

/// Leaves out the session id in the details, it would allow to take over the session.
fn describe(event: &Value) -> String {
    let mut text = format!(
        "{} of {}",
        event["type"].as_str().unwrap_or("?"),
        event["principal"].as_str().unwrap_or("?")
    );
    let data = &event["data"];
    if let Some(class) = data["type"].as_str() {
        text.push_str(&format!(
            ": {}",
            class.rsplit('.').next().unwrap_or_default()
        ));
    }
    if let Some(message) = data["message"].as_str() {
        text.push_str(&format!(" ({message})"));
    }
    if let Some(target) = data["target"].as_str() {
        text.push_str(&format!(" as {target}"));
    }
    text
}

fn line(event: &str, group: &Group) -> String {
    let mut line = format!("{}x {event}, last {}", group.count, group.last);
    if !group.addresses.is_empty() {
        let addresses: Vec<&str> = group.addresses.iter().copied().collect();
        line.push_str(&format!(", from {}", addresses.join(", ")));
    }
    line
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn events() -> Value {
        let failure = |second: u8, address: &str| {
            json!({
                "principal": "bob", "type": "AUTHENTICATION_FAILURE",
                "timestamp": format!("2026-12-26T12:06:0{second}Z"),
                "data": {
                    "type": "org.springframework.security.authentication.BadCredentialsException",
                    "message": "Bad credentials",
                    "details": { "remoteAddress": address, "sessionId": "8F2A" }
                }
            })
        };
        json!({ "events": [
            failure(1, "10.0.0.2"),
            failure(2, "10.0.0.1"),
            { "principal": "anonymousUser", "type": "AUTHORIZATION_FAILURE", "timestamp": "2026-12-26T12:06:05Z", "data": {} }
        ] })
    }

    #[test]
    fn counts_equal_events_without_the_session() {
        assert_eq!(
            summarize(&events(), None),
            "1x AUTHORIZATION_FAILURE of anonymousUser, last 2026-12-26T12:06:05Z\n\
             2x AUTHENTICATION_FAILURE of bob: BadCredentialsException (Bad credentials), last 2026-12-26T12:06:02Z, from 10.0.0.1, 10.0.0.2"
        );
    }

    #[test]
    fn filters_events() {
        assert!(summarize(&events(), Some("BOB")).starts_with("2x "));
        assert_eq!(
            summarize(&events(), Some("carol")),
            "No audit event contains 'carol'."
        );
        assert_eq!(
            summarize(&json!({ "events": [] }), None),
            "No audit events recorded."
        );
    }
}
