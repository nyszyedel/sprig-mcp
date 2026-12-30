use serde_json::Value;

/// The sessions of a user. Their ids are left out, because whoever knows one can take the session over.
pub fn summarize(sessions: &Value, username: &str) -> String {
    let sessions = sessions["sessions"].as_array();
    let mut lines: Vec<String> = sessions
        .into_iter()
        .flatten()
        .map(|session| {
            let text = |field: &str| session[field].as_str().unwrap_or("?");
            let expired = if session["expired"] == true {
                ", expired"
            } else {
                ""
            };
            let attributes: Vec<&str> = session["attributeNames"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            format!(
                "Created {}, last used {}, ends after {} minutes without a request{expired}\n  holds {}",
                text("creationTime"),
                text("lastAccessedTime"),
                session["maxInactiveInterval"].as_u64().unwrap_or_default() / 60,
                if attributes.is_empty() {
                    "nothing".to_owned()
                } else {
                    attributes.join(", ")
                }
            )
        })
        .collect();
    if lines.is_empty() {
        return format!("'{username}' has no session.");
    }
    let count = match lines.len() {
        1 => "1 session".to_owned(),
        count => format!("{count} sessions"),
    };
    lines.insert(0, format!("'{username}' has {count}:"));
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn describes_sessions_without_their_ids() {
        let sessions = json!({ "sessions": [{
            "id": "4db5efcc-99cb-4d05-a52c-b49acfbb7ea9",
            "attributeNames": ["SPRING_SECURITY_CONTEXT", "cart"],
            "creationTime": "2026-12-30T10:00:00Z",
            "lastAccessedTime": "2026-12-30T12:00:00Z",
            "maxInactiveInterval": 1800,
            "expired": false
        }] });
        assert_eq!(
            summarize(&sessions, "alice"),
            "'alice' has 1 session:\n\
             Created 2026-12-30T10:00:00Z, last used 2026-12-30T12:00:00Z, ends after 30 minutes without a request\n  \
             holds SPRING_SECURITY_CONTEXT, cart"
        );
        assert_eq!(
            summarize(&json!({ "sessions": [] }), "bob"),
            "'bob' has no session."
        );
    }
}
