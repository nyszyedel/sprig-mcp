use std::{fs, path::Path};

use anyhow::{Context, Result, bail};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
struct ConfigFile {
    #[serde(rename = "app", default)]
    apps: Vec<AppEntry>,
}

#[derive(Debug, PartialEq, Deserialize)]
pub struct AppEntry {
    pub name: String,
    pub url: String,
}

pub fn read(path: &Path) -> Result<Vec<AppEntry>> {
    let text = fs::read_to_string(path)
        .with_context(|| format!("could not read config file {}", path.display()))?;
    parse(&text).with_context(|| format!("invalid config file {}", path.display()))
}

fn parse(text: &str) -> Result<Vec<AppEntry>> {
    let file: ConfigFile = toml::from_str(text)?;
    if file.apps.is_empty() {
        bail!("no [[app]] entries");
    }
    Ok(file.apps)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_applications() {
        let apps = parse(
            r#"
            [[app]]
            name = "orders"
            url = "http://localhost:8080/actuator"

            [[app]]
            name = "billing"
            url = "http://localhost:8081/actuator"
            "#,
        )
        .unwrap();

        assert_eq!(
            apps,
            vec![
                AppEntry {
                    name: "orders".to_owned(),
                    url: "http://localhost:8080/actuator".to_owned(),
                },
                AppEntry {
                    name: "billing".to_owned(),
                    url: "http://localhost:8081/actuator".to_owned(),
                },
            ]
        );
    }

    #[test]
    fn needs_at_least_one_application() {
        assert_eq!(parse("").unwrap_err().to_string(), "no [[app]] entries");
    }

    #[test]
    fn names_the_file_that_cannot_be_read() {
        let error = read(Path::new("does-not-exist/sprig.toml")).unwrap_err();
        assert_eq!(
            error.to_string(),
            "could not read config file does-not-exist/sprig.toml"
        );
    }

    #[test]
    fn needs_name_and_url() {
        let error = parse("[[app]]\nname = \"orders\"").unwrap_err();
        assert!(error.to_string().contains("missing field `url`"), "{error}");
    }
}
