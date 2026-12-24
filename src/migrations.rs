use serde_json::Value;

const LIMIT: usize = 30;

pub fn flyway(report: &Value) -> String {
    let mut lines: Vec<String> = Vec::new();
    for (context, beans) in contexts(report, "flywayBeans") {
        for (bean, content) in beans {
            let migrations: Vec<&Value> = content["migrations"]
                .as_array()
                .into_iter()
                .flatten()
                .collect();
            let current = migrations
                .iter()
                .filter(|migration| migration["state"] == "SUCCESS")
                .filter_map(|migration| migration["version"].as_str())
                .next_back()
                .unwrap_or("none");
            let pending = migrations
                .iter()
                .filter(|migration| migration["state"] == "PENDING")
                .count();
            lines.push(format!(
                "Flyway {bean} ({context}): schema version {current}, {pending} pending"
            ));
            lines.extend(latest(migrations.iter().map(|migration| {
                let mut line = format!(
                    "  {} {}: {}",
                    migration["version"].as_str().unwrap_or("repeatable"),
                    migration["description"].as_str().unwrap_or_default(),
                    migration["state"].as_str().unwrap_or("?")
                );
                if let Some(installed) = migration["installedOn"].as_str() {
                    line.push_str(&format!(" on {installed}"));
                }
                line
            })));
        }
    }
    if lines.is_empty() {
        return "No Flyway bean found.".to_owned();
    }
    lines.join("\n")
}

pub fn liquibase(report: &Value) -> String {
    let mut lines: Vec<String> = Vec::new();
    for (context, beans) in contexts(report, "liquibaseBeans") {
        for (bean, content) in beans {
            let change_sets: Vec<&Value> = content["changeSets"]
                .as_array()
                .into_iter()
                .flatten()
                .collect();
            lines.push(format!(
                "Liquibase {bean} ({context}): {} change sets applied",
                change_sets.len()
            ));
            lines.extend(latest(change_sets.iter().map(|change_set| {
                format!(
                    "  {}::{}::{}: {} {} on {}",
                    change_set["changeLog"].as_str().unwrap_or("?"),
                    change_set["id"].as_str().unwrap_or("?"),
                    change_set["author"].as_str().unwrap_or("?"),
                    change_set["description"].as_str().unwrap_or_default(),
                    change_set["execType"].as_str().unwrap_or("?"),
                    change_set["dateExecuted"].as_str().unwrap_or("?")
                )
            })));
        }
    }
    if lines.is_empty() {
        return "No Liquibase bean found.".to_owned();
    }
    lines.join("\n")
}

fn contexts<'a>(
    report: &'a Value,
    key: &'a str,
) -> impl Iterator<Item = (&'a str, impl Iterator<Item = (&'a String, &'a Value)>)> {
    report["contexts"]
        .as_object()
        .into_iter()
        .flatten()
        .map(move |(context, content)| {
            (
                context.as_str(),
                content[key].as_object().into_iter().flatten(),
            )
        })
}

fn latest(lines: impl Iterator<Item = String>) -> Vec<String> {
    let lines: Vec<String> = lines.collect();
    if lines.len() <= LIMIT {
        return lines;
    }
    let mut shown = vec![format!("  ... {} older ones", lines.len() - LIMIT)];
    shown.extend(lines.into_iter().rev().take(LIMIT).rev());
    shown
}

/// Flyway migrations that failed or were not applied.
pub fn problems(report: &Value) -> Vec<String> {
    contexts(report, "flywayBeans")
        .flat_map(|(_, beans)| beans)
        .flat_map(|(_, content)| content["migrations"].as_array().into_iter().flatten())
        .filter(|migration| {
            let state = migration["state"].as_str().unwrap_or_default();
            state == "PENDING" || state.contains("FAILED")
        })
        .map(|migration| {
            format!(
                "{} {} is {}",
                migration["version"].as_str().unwrap_or("repeatable"),
                migration["description"].as_str().unwrap_or_default(),
                migration["state"].as_str().unwrap_or_default()
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn shows_the_schema_version_and_pending_migrations() {
        let report = json!({ "contexts": { "application": { "flywayBeans": { "flyway": { "migrations": [
            { "version": "1", "description": "init", "state": "SUCCESS", "installedOn": "2026-11-02T09:14:00.000Z" },
            { "version": "2", "description": "add order status", "state": "SUCCESS", "installedOn": "2026-12-01T10:00:00.000Z" },
            { "version": null, "description": "refresh views", "state": "SUCCESS", "installedOn": "2026-12-01T10:00:01.000Z" },
            { "version": "3", "description": "add index", "state": "PENDING" }
        ]}}}}});
        assert_eq!(
            flyway(&report),
            "Flyway flyway (application): schema version 2, 1 pending\n  \
             1 init: SUCCESS on 2026-11-02T09:14:00.000Z\n  \
             2 add order status: SUCCESS on 2026-12-01T10:00:00.000Z\n  \
             repeatable refresh views: SUCCESS on 2026-12-01T10:00:01.000Z\n  \
             3 add index: PENDING"
        );
    }

    #[test]
    fn keeps_only_the_latest_migrations() {
        let migrations: Vec<Value> = (1..=32)
            .map(|version| json!({ "version": version.to_string(), "description": "step", "state": "SUCCESS" }))
            .collect();
        let report = json!({ "contexts": { "application": { "flywayBeans": { "flyway": { "migrations": migrations }}}}});
        let summary = flyway(&report);
        assert!(summary.starts_with("Flyway flyway (application): schema version 32, 0 pending\n  ... 2 older ones\n  3 step"));
        assert!(summary.ends_with("32 step: SUCCESS"));
    }

    #[test]
    fn lists_applied_liquibase_change_sets() {
        let report = json!({ "contexts": { "application": { "liquibaseBeans": { "liquibase": { "changeSets": [
            {
                "changeLog": "db/changelog/db.changelog-master.yaml",
                "id": "1",
                "author": "alice",
                "description": "createTable tableName=customer",
                "execType": "EXECUTED",
                "dateExecuted": "2026-12-01T10:00:00.000Z"
            }
        ]}}}}});
        assert_eq!(
            liquibase(&report),
            "Liquibase liquibase (application): 1 change sets applied\n  \
             db/changelog/db.changelog-master.yaml::1::alice: createTable tableName=customer EXECUTED on 2026-12-01T10:00:00.000Z"
        );
    }

    #[test]
    fn reports_a_missing_flyway_bean() {
        assert_eq!(
            flyway(&json!({ "contexts": { "application": { "flywayBeans": {} } } })),
            "No Flyway bean found."
        );
    }

    #[test]
    fn finds_failed_and_pending_migrations() {
        let migration = |version: &str, state: &str| json!({ "version": version, "description": "orders", "state": state });
        let report = json!({ "contexts": { "application": { "flywayBeans": { "flyway": { "migrations": [
            migration("1", "SUCCESS"), migration("2", "FAILED"), migration("3", "PENDING")
        ] } } } } });
        assert_eq!(
            problems(&report),
            ["2 orders is FAILED", "3 orders is PENDING"]
        );
    }
}
