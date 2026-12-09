use serde_json::{Map, Value};

const LIMIT: usize = 30;

pub fn summarize(conditions: &Value, query: &str) -> String {
    let needle = query.to_lowercase();
    let mut report: Vec<(String, String)> = Vec::new();
    for context in contexts(conditions) {
        for (name, outcome) in context["negativeMatches"].as_object().into_iter().flatten() {
            if matches(name, &needle) {
                report.push((name.clone(), inactive(name, outcome)));
            }
        }
        for (name, outcomes) in context["positiveMatches"].as_object().into_iter().flatten() {
            if matches(name, &needle) {
                report.push((name.clone(), active(name, outcomes)));
            }
        }
        for name in context["unconditionalClasses"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if matches(name, &needle) {
                report.push((name.to_owned(), format!("{name}: active (unconditional)")));
            }
        }
    }
    if report.is_empty() {
        return format!(
            "No auto-configuration or bean method contains '{query}'. Auto-configurations of modules that are not on the classpath are not listed."
        );
    }
    report.sort();
    let total = report.len();
    let mut lines: Vec<String> = report
        .into_iter()
        .take(LIMIT)
        .map(|(_, entry)| entry)
        .collect();
    if total > LIMIT {
        lines.push(format!(
            "... and {} more. Use a more specific query.",
            total - LIMIT
        ));
    }
    lines.join("\n\n")
}

fn contexts(conditions: &Value) -> impl Iterator<Item = &Value> {
    conditions["contexts"]
        .as_object()
        .into_iter()
        .flat_map(Map::values)
}

fn matches(name: &str, query: &str) -> bool {
    name.to_lowercase().contains(query)
}

fn inactive(name: &str, outcome: &Value) -> String {
    let mut lines = vec![format!("{name}: NOT active")];
    lines.extend(outcomes(&outcome["notMatched"]).map(|line| format!("  failed: {line}")));
    lines.extend(outcomes(&outcome["matched"]).map(|line| format!("  passed: {line}")));
    lines.join("\n")
}

fn active(name: &str, matched: &Value) -> String {
    let mut lines = vec![format!("{name}: active")];
    lines.extend(outcomes(matched).map(|line| format!("  passed: {line}")));
    lines.join("\n")
}

fn outcomes(value: &Value) -> impl Iterator<Item = String> {
    value.as_array().into_iter().flatten().map(|outcome| {
        format!(
            "{}: {}",
            outcome["condition"].as_str().unwrap_or("unknown condition"),
            outcome["message"].as_str().unwrap_or("")
        )
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn conditions() -> Value {
        json!({ "contexts": { "application": {
            "positiveMatches": {
                "JacksonAutoConfiguration": [
                    { "condition": "OnClassCondition", "message": "@ConditionalOnClass found required class 'tools.jackson.databind.json.JsonMapper'" }
                ]
            },
            "negativeMatches": {
                "DataSourceAutoConfiguration": {
                    "notMatched": [
                        { "condition": "OnClassCondition", "message": "@ConditionalOnClass did not find required class 'javax.sql.DataSource'" }
                    ],
                    "matched": []
                },
                "AuditAutoConfiguration": {
                    "notMatched": [
                        { "condition": "OnBeanCondition", "message": "@ConditionalOnBean did not find any beans of type AuditEventRepository" }
                    ],
                    "matched": [
                        { "condition": "OnPropertyCondition", "message": "@ConditionalOnBooleanProperty (management.auditevents.enabled=true) matched" }
                    ]
                }
            },
            "unconditionalClasses": [
                "org.springframework.boot.autoconfigure.context.ConfigurationPropertiesAutoConfiguration"
            ]
        } } })
    }

    #[test]
    fn explains_why_auto_configuration_is_not_active() {
        assert_eq!(
            summarize(&conditions(), "datasource"),
            "DataSourceAutoConfiguration: NOT active\n  \
             failed: OnClassCondition: @ConditionalOnClass did not find required class 'javax.sql.DataSource'"
        );
    }

    #[test]
    fn lists_failed_before_passed_conditions() {
        assert_eq!(
            summarize(&conditions(), "Audit"),
            "AuditAutoConfiguration: NOT active\n  \
             failed: OnBeanCondition: @ConditionalOnBean did not find any beans of type AuditEventRepository\n  \
             passed: OnPropertyCondition: @ConditionalOnBooleanProperty (management.auditevents.enabled=true) matched"
        );
    }

    #[test]
    fn shows_active_and_unconditional_auto_configurations() {
        assert_eq!(
            summarize(&conditions(), "jackson"),
            "JacksonAutoConfiguration: active\n  \
             passed: OnClassCondition: @ConditionalOnClass found required class 'tools.jackson.databind.json.JsonMapper'"
        );
        assert_eq!(
            summarize(&conditions(), "ConfigurationProperties"),
            "org.springframework.boot.autoconfigure.context.ConfigurationPropertiesAutoConfiguration: active (unconditional)"
        );
    }

    #[test]
    fn reports_when_nothing_matches() {
        assert_eq!(
            summarize(&conditions(), "kafka"),
            "No auto-configuration or bean method contains 'kafka'. Auto-configurations of modules that are not on the classpath are not listed."
        );
    }
}
