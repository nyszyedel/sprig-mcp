use serde_json::Value;

const LIMIT: usize = 30;

pub fn summarize(loggers: &Value, query: &str) -> String {
    let needle = query.to_lowercase();
    let mut lines: Vec<String> = Vec::new();
    for (name, logger) in loggers["groups"].as_object().into_iter().flatten() {
        if name.to_lowercase().contains(&needle) {
            let members: Vec<&str> = logger["members"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            lines.push(format!(
                "group {name}: {} (members: {})",
                configured(logger),
                members.join(", ")
            ));
        }
    }
    for (name, logger) in loggers["loggers"].as_object().into_iter().flatten() {
        if name.to_lowercase().contains(&needle) {
            let effective = logger["effectiveLevel"].as_str().unwrap_or("?");
            match logger["configuredLevel"].as_str() {
                Some(level) => lines.push(format!("{name}: {effective} (configured {level})")),
                None => lines.push(format!("{name}: {effective} (inherited)")),
            }
        }
    }
    if lines.is_empty() {
        return format!("No logger or logger group contains '{query}'.");
    }
    let total = lines.len();
    lines.truncate(LIMIT);
    if total > LIMIT {
        lines.push(format!(
            "... and {} more. Use a more specific query.",
            total - LIMIT
        ));
    }
    lines.join("\n")
}

pub fn changed(name: &str, logger: &Value) -> String {
    let effective = logger["effectiveLevel"].as_str().unwrap_or("?");
    match logger["configuredLevel"].as_str() {
        Some(level) => format!("{name} is now configured as {level}, effective {effective}."),
        None => format!("{name} has no configured level now and inherits {effective}."),
    }
}

fn configured(group: &Value) -> String {
    match group["configuredLevel"].as_str() {
        Some(level) => format!("configured {level}"),
        None => "no level configured".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn loggers() -> Value {
        json!({
            "levels": ["OFF", "ERROR", "WARN", "INFO", "DEBUG", "TRACE"],
            "loggers": {
                "ROOT": { "configuredLevel": "INFO", "effectiveLevel": "INFO" },
                "org.springframework.security": { "configuredLevel": "DEBUG", "effectiveLevel": "DEBUG" },
                "org.springframework.security.web": { "effectiveLevel": "DEBUG" }
            },
            "groups": {
                "web": { "members": ["org.springframework.web", "org.springframework.http"] }
            }
        })
    }

    #[test]
    fn shows_effective_and_configured_levels() {
        assert_eq!(
            summarize(&loggers(), "Security"),
            "org.springframework.security: DEBUG (configured DEBUG)\n\
             org.springframework.security.web: DEBUG (inherited)"
        );
    }

    #[test]
    fn shows_logger_groups() {
        assert_eq!(
            summarize(&loggers(), "web"),
            "group web: no level configured (members: org.springframework.web, org.springframework.http)\n\
             org.springframework.security.web: DEBUG (inherited)"
        );
    }

    #[test]
    fn confirms_a_changed_level() {
        assert_eq!(
            changed(
                "com.example",
                &json!({ "configuredLevel": "DEBUG", "effectiveLevel": "DEBUG" })
            ),
            "com.example is now configured as DEBUG, effective DEBUG."
        );
        assert_eq!(
            changed("com.example", &json!({ "effectiveLevel": "INFO" })),
            "com.example has no configured level now and inherits INFO."
        );
    }

    #[test]
    fn reports_when_nothing_matches() {
        assert_eq!(
            summarize(&loggers(), "hibernate"),
            "No logger or logger group contains 'hibernate'."
        );
    }
}
