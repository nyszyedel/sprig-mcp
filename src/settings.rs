use std::{fs, path::Path};

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use crate::actuator::Auth;

#[derive(Debug, Deserialize)]
struct ConfigFile {
    #[serde(rename = "app", default)]
    apps: Vec<AppEntry>,
}

#[derive(Debug, PartialEq, Deserialize)]
pub struct AppEntry {
    pub name: String,
    pub url: String,
    #[serde(default)]
    username: Option<String>,
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    token: Option<String>,
}

impl AppEntry {
    /// Credentials of this application, or `None` to use the ones given on the command line.
    pub fn auth(&self) -> Result<Option<Auth>> {
        match (&self.username, &self.password, &self.token) {
            (None, None, None) => Ok(None),
            (Some(username), Some(password), None) => Ok(Some(Auth::Basic {
                username: username.clone(),
                password: password.clone(),
            })),
            (None, None, Some(token)) => Ok(Some(Auth::Bearer(token.clone()))),
            (_, _, Some(_)) => bail!(
                "application '{}' has both a token and a user name",
                self.name
            ),
            _ => bail!(
                "application '{}' needs both username and password",
                self.name
            ),
        }
    }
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
                entry("orders", "http://localhost:8080/actuator"),
                entry("billing", "http://localhost:8081/actuator"),
            ]
        );
    }

    #[test]
    fn reads_credentials_per_application() {
        let apps = parse(
            r#"
            [[app]]
            name = "orders"
            url = "http://localhost:8080/actuator"
            username = "admin"
            password = "secret"

            [[app]]
            name = "billing"
            url = "http://localhost:8081/actuator"
            token = "abc.def.ghi"

            [[app]]
            name = "local"
            url = "http://localhost:8082/actuator"
            "#,
        )
        .unwrap();

        let auths: Vec<String> = apps
            .iter()
            .map(|app| format!("{:?}", app.auth().unwrap()))
            .collect();
        assert_eq!(
            auths,
            ["Some(Basic(admin, ***))", "Some(Bearer(***))", "None"]
        );
    }

    #[test]
    fn rejects_incomplete_credentials() {
        let mut app = entry("orders", "http://localhost:8080/actuator");
        app.username = Some("admin".to_owned());
        assert_eq!(
            app.auth().unwrap_err().to_string(),
            "application 'orders' needs both username and password"
        );

        app.token = Some("abc".to_owned());
        assert_eq!(
            app.auth().unwrap_err().to_string(),
            "application 'orders' has both a token and a user name"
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

    fn entry(name: &str, url: &str) -> AppEntry {
        AppEntry {
            name: name.to_owned(),
            url: url.to_owned(),
            username: None,
            password: None,
            token: None,
        }
    }
}
