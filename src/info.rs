use serde_json::Value;

use crate::certificates;

pub fn summarize(info: &Value) -> String {
    let mut lines = Vec::new();
    flatten(String::new(), info, &mut lines);
    if lines.is_empty() {
        return "The application provides no information. Add the build version with the build-info goal of spring-boot-maven-plugin or springBoot { buildInfo() } in Gradle, and Java details with management.info.java.enabled=true.".to_owned();
    }
    lines.join("\n")
}

fn flatten(path: String, value: &Value, lines: &mut Vec<String>) {
    if path == "ssl"
        && let Some(certificates) = certificates::info_lines(value)
    {
        lines.extend(certificates);
        return;
    }
    match value {
        Value::Object(fields) => {
            for (key, value) in fields {
                let path = if path.is_empty() {
                    key.clone()
                } else {
                    format!("{path}.{key}")
                };
                flatten(path, value, lines);
            }
        }
        Value::String(text) => lines.push(format!("{path}: {text}")),
        _ => lines.push(format!("{path}: {value}")),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn lists_nested_values_with_their_path() {
        let info = json!({
            "build": { "version": "2.3.1", "time": "2026-12-10T09:12:00Z" },
            "git": { "branch": "main", "commit": { "id": "a1b2c3d" } },
            "java": { "version": "25", "ports": [8080] }
        });
        let summary = summarize(&info);
        let mut lines: Vec<&str> = summary.lines().collect();
        lines.sort_unstable();
        assert_eq!(
            lines,
            [
                "build.time: 2026-12-10T09:12:00Z",
                "build.version: 2.3.1",
                "git.branch: main",
                "git.commit.id: a1b2c3d",
                "java.ports: [8080]",
                "java.version: 25"
            ]
        );
    }

    #[test]
    fn explains_an_empty_response() {
        assert!(summarize(&json!({})).starts_with("The application provides no information."));
    }
}
