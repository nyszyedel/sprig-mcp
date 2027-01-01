mod actuator;
mod auditevents;
mod beans;
mod breakers;
mod caches;
mod certificates;
mod check;
mod conditions;
mod config;
mod configprops;
mod dependencies;
mod diagnosis;
mod duration;
mod exceptions;
mod gateway;
mod health;
mod heap;
mod hprof;
mod http;
mod httpexchanges;
mod info;
mod integration;
mod kafka;
mod logfile;
mod loggers;
mod mappings;
mod memory;
mod metrics;
mod migrations;
mod modules;
mod osv;
mod pools;
mod profile;
mod prometheus;
mod prompts;
mod quartz;
mod request;
mod scheduledtasks;
mod security;
mod server;
mod sessions;
mod settings;
mod snapshot;
mod startup;
mod threaddump;
mod threads;
mod traffic;

use std::{
    collections::HashSet,
    fs,
    net::SocketAddr,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result, bail};
use clap::{Parser, builder::NonEmptyStringValueParser};
use reqwest::Certificate;
use rmcp::{ServiceExt, transport::stdio};

use crate::{
    actuator::{Actuator, Auth},
    diagnosis::Format,
    server::{App, Permissions, Sprig},
};

/// MCP server that lets AI agents inspect a running Spring Boot application.
#[derive(Debug, Parser)]
#[command(version)]
struct Args {
    /// Base URL of the Actuator endpoints.
    #[arg(
        long,
        default_value = "http://localhost:8080/actuator",
        conflicts_with_all = ["app", "config"]
    )]
    url: String,

    /// Application to inspect as name=url, repeatable to inspect several, e.g. --app orders=http://localhost:8080/actuator.
    #[arg(long, value_parser = named_url, conflicts_with = "config")]
    app: Vec<(String, String)>,

    /// TOML file that lists the applications to inspect, see the README.
    #[arg(long, env = "SPRIG_CONFIG")]
    config: Option<PathBuf>,

    /// User name for HTTP basic authentication.
    #[arg(
        long,
        env = "SPRIG_USERNAME",
        hide_env_values = true,
        requires = "password"
    )]
    username: Option<String>,

    /// Password for HTTP basic authentication.
    #[arg(
        long,
        env = "SPRIG_PASSWORD",
        hide_env_values = true,
        requires = "username"
    )]
    password: Option<String>,

    /// Bearer token, e.g. a JWT.
    #[arg(
        long,
        env = "SPRIG_TOKEN",
        hide_env_values = true,
        conflicts_with = "username"
    )]
    token: Option<String>,

    /// Seconds to wait for an answer of the application.
    #[arg(
        long,
        env = "SPRIG_TIMEOUT",
        default_value_t = 30,
        value_parser = clap::value_parser!(u64).range(1..)
    )]
    timeout: u64,

    /// PEM file with CA certificates to trust besides those of the operating system.
    #[arg(long, env = "SPRIG_CA_CERT")]
    ca_cert: Option<PathBuf>,

    /// Print which tools work for the configured applications and exit.
    #[arg(long, conflicts_with = "http")]
    check: bool,

    /// Print the problems of the configured applications and exit, with an error code if there are any.
    #[arg(long, conflicts_with_all = ["http", "check"])]
    diagnose: bool,

    /// Seconds to wait before --diagnose until the applications are up, for a deployment that has just started.
    #[arg(long, value_name = "SECONDS", requires = "diagnose")]
    wait: Option<u64>,

    /// Text of a known problem that --diagnose leaves out, repeatable, e.g. --ignore "mail is DOWN".
    #[arg(
        long,
        env = "SPRIG_IGNORE",
        value_name = "TEXT",
        value_delimiter = '\n'
    )]
    ignore: Vec<String>,

    /// How --diagnose prints the problems.
    #[arg(long, value_enum, default_value_t, requires = "diagnose")]
    format: Format,

    /// Write the state of the application to a file and exit, to see later what changed.
    #[arg(long, value_name = "FILE", conflicts_with_all = ["http", "check", "diagnose"])]
    snapshot: Option<PathBuf>,

    /// Print what changed in the application since a --snapshot and exit, e.g. after a deployment.
    #[arg(long, value_name = "FILE", conflicts_with_all = ["http", "check", "diagnose", "snapshot"])]
    changes_since: Option<PathBuf>,

    /// Offer all tools, also those the running applications do not expose the endpoints for.
    #[arg(long, env = "SPRIG_ALL_TOOLS")]
    all_tools: bool,

    /// Allow tools that change the running application: set_log_level, evict_cache and refresh_config.
    #[arg(long)]
    allow_writes: bool,

    /// Allow heap_histogram, which makes the application write a heap dump and pauses it meanwhile.
    #[arg(long)]
    allow_heap_dump: bool,

    /// Allow vulnerabilities, which sends the names and versions of the application's libraries to osv.dev.
    #[arg(long)]
    osv: bool,

    /// Serve MCP over streamable HTTP on this address instead of stdio, e.g. 127.0.0.1:3000. Clients connect to /mcp.
    #[arg(long, env = "SPRIG_HTTP")]
    http: Option<SocketAddr>,

    /// Extra host name the HTTP server answers to besides localhost, repeatable, e.g. --allowed-host sprig when it runs in a container.
    #[arg(
        long,
        env = "SPRIG_ALLOWED_HOSTS",
        value_delimiter = ',',
        requires = "http"
    )]
    allowed_host: Vec<String>,

    /// Bearer token that HTTP clients have to send.
    #[arg(
        long,
        env = "SPRIG_HTTP_TOKEN",
        hide_env_values = true,
        value_parser = NonEmptyStringValueParser::new(),
        requires = "http"
    )]
    http_token: Option<String>,
}

impl Args {
    fn check_writes(&self) -> Result<()> {
        let public = self.http.is_some_and(|addr| !addr.ip().is_loopback());
        if self.allow_writes && public && self.http_token.is_none() {
            bail!("--allow-writes on an address other than localhost needs --http-token");
        }
        Ok(())
    }

    /// A list in YAML ends with an empty line, which every problem would contain.
    fn known_problems(&self) -> Vec<String> {
        let texts = self.ignore.iter().map(|text| text.trim());
        texts
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
            .collect()
    }

    fn apps(self) -> Result<Vec<App>> {
        let targets: Vec<(String, String, Option<Auth>)> = if let Some(path) = &self.config {
            settings::read(path)?
                .into_iter()
                .map(|entry| {
                    let auth = entry.auth()?;
                    Ok((entry.name, entry.url, auth))
                })
                .collect::<Result<_>>()?
        } else if self.app.is_empty() {
            vec![("app".to_owned(), self.url.clone(), None)]
        } else {
            self.app
                .iter()
                .map(|(name, url)| (name.clone(), url.clone(), None))
                .collect()
        };
        let mut names = HashSet::new();
        for (name, _, _) in &targets {
            if !names.insert(name.as_str()) {
                bail!("application '{name}' is configured twice");
            }
        }
        let timeout = Duration::from_secs(self.timeout);
        let certificates = self
            .ca_cert
            .as_deref()
            .map(certificates)
            .transpose()?
            .unwrap_or_default();
        let default_auth = self.auth();
        targets
            .into_iter()
            .map(|(name, url, auth)| {
                let auth = auth.unwrap_or_else(|| default_auth.clone());
                Ok(App {
                    name,
                    actuator: Actuator::trusting(&url, auth, &certificates)?.with_timeout(timeout),
                    url,
                })
            })
            .collect()
    }

    fn auth(self) -> Auth {
        match (self.username, self.password, self.token) {
            (Some(username), Some(password), _) => Auth::Basic { username, password },
            (_, _, Some(token)) => Auth::Bearer(token),
            _ => Auth::None,
        }
    }
}

fn certificates(path: &Path) -> Result<Vec<Certificate>> {
    let pem = fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
    let certificates = Certificate::from_pem_bundle(&pem)
        .with_context(|| format!("{} is not a PEM file", path.display()))?;
    if certificates.is_empty() {
        bail!("{} contains no certificate", path.display());
    }
    Ok(certificates)
}

fn named_url(value: &str) -> Result<(String, String), String> {
    match value.split_once('=') {
        Some((name, url)) if !name.is_empty() && !url.is_empty() => {
            Ok((name.to_owned(), url.to_owned()))
        }
        _ => Err(format!("expected name=url, got '{value}'")),
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();
    args.check_writes()?;
    let permissions = Permissions {
        writes: args.allow_writes,
        heap_dump: args.allow_heap_dump,
        osv: args.osv,
    };
    let http = args.http;
    let allowed_hosts = args.allowed_host.clone();
    let token = args.http_token.clone();
    let only_check = args.check;
    let only_diagnose = args.diagnose;
    let wait = Duration::from_secs(args.wait.unwrap_or_default());
    let known = args.known_problems();
    let format = args.format;
    let save_to = args.snapshot.clone();
    let compare_with = args.changes_since.clone();
    let all_tools = args.all_tools;
    let apps = args.apps()?;
    if only_check {
        return check::run(&apps).await;
    }
    if only_diagnose {
        return diagnosis::print(&apps, wait, &known, format).await;
    }
    if let Some(path) = save_to {
        return snapshot::save(&apps, &path).await;
    }
    if let Some(path) = compare_with {
        return snapshot::print_changes(&apps, &path).await;
    }
    let unusable = if all_tools {
        Vec::new()
    } else {
        check::unusable_tools(&apps).await
    };
    let sprig = Sprig::new(apps, permissions).without(unusable);
    match http {
        Some(addr) => http::serve(sprig, addr, allowed_hosts, token).await,
        None => {
            sprig.serve(stdio()).await?.waiting().await?;
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_named_urls() {
        assert_eq!(
            named_url("orders=http://localhost:8080/actuator"),
            Ok((
                "orders".to_owned(),
                "http://localhost:8080/actuator".to_owned()
            ))
        );
        assert!(named_url("orders").is_err());
        assert!(named_url("=http://localhost").is_err());
        assert!(named_url("orders=").is_err());
    }

    #[test]
    fn rejects_duplicate_application_names() {
        let args = Args::try_parse_from([
            "sprig-mcp",
            "--app=orders=http://localhost:8080/actuator",
            "--app=orders=http://localhost:8081/actuator",
        ])
        .unwrap();
        assert_eq!(
            args.apps().unwrap_err().to_string(),
            "application 'orders' is configured twice"
        );
    }

    #[test]
    fn builds_applications_from_config_file() {
        let path = std::env::temp_dir().join(format!("sprig-{}.toml", std::process::id()));
        std::fs::write(
            &path,
            r#"
            [[app]]
            name = "orders"
            url = "http://localhost:8080/actuator"

            [[app]]
            name = "billing"
            url = "http://localhost:8081/actuator/"
            token = "abc"
            "#,
        )
        .unwrap();
        let args = Args::try_parse_from(["sprig-mcp", "--config", path.to_str().unwrap()]).unwrap();

        let apps = args.apps();
        std::fs::remove_file(&path).unwrap();
        let names: Vec<(String, String)> = apps
            .unwrap()
            .into_iter()
            .map(|app| (app.name, app.url))
            .collect();
        assert_eq!(
            names,
            [
                (
                    "orders".to_owned(),
                    "http://localhost:8080/actuator".to_owned()
                ),
                (
                    "billing".to_owned(),
                    "http://localhost:8081/actuator/".to_owned()
                ),
            ]
        );
    }

    #[test]
    fn config_file_replaces_app_and_url() {
        for flag in [
            "--app=orders=http://localhost:8080/actuator",
            "--url=http://localhost:8080/actuator",
        ] {
            let error =
                Args::try_parse_from(["sprig-mcp", "--config=sprig.toml", flag]).unwrap_err();
            assert_eq!(error.kind(), clap::error::ErrorKind::ArgumentConflict);
        }
    }

    #[test]
    fn allowed_hosts_need_http() {
        let error = Args::try_parse_from(["sprig-mcp", "--allowed-host=sprig"]).unwrap_err();
        assert_eq!(
            error.kind(),
            clap::error::ErrorKind::MissingRequiredArgument
        );
    }

    #[test]
    fn wait_needs_diagnose() {
        assert!(Args::try_parse_from(["sprig-mcp", "--wait=60"]).is_err());
        let args = Args::try_parse_from(["sprig-mcp", "--diagnose", "--wait=60"]).unwrap();
        assert_eq!(args.wait, Some(60));
    }

    #[test]
    fn skips_empty_lines_in_known_problems() {
        let args = Args::try_parse_from(["sprig-mcp", "--ignore=mail, SMTP\n heap\n", "--ignore="]);
        assert_eq!(args.unwrap().known_problems(), ["mail, SMTP", "heap"]);
    }

    #[test]
    fn rejects_an_empty_http_token() {
        assert!(
            Args::try_parse_from(["sprig-mcp", "--http=127.0.0.1:3000", "--http-token="]).is_err()
        );
    }

    #[test]
    fn public_writes_need_a_token() {
        let check = |flags: &[&str]| {
            Args::try_parse_from(["sprig-mcp", "--allow-writes"].iter().chain(flags))
                .unwrap()
                .check_writes()
        };
        assert!(check(&["--http=0.0.0.0:3000"]).is_err());
        assert!(check(&["--http=0.0.0.0:3000", "--http-token=secret"]).is_ok());
        assert!(check(&["--http=127.0.0.1:3000"]).is_ok());
        assert!(check(&[]).is_ok());
    }

    #[test]
    fn rejects_a_timeout_of_zero() {
        assert!(Args::try_parse_from(["sprig-mcp", "--timeout=0"]).is_err());
    }

    #[test]
    fn rejects_files_without_a_certificate() {
        let error = certificates(Path::new("Cargo.toml")).unwrap_err();
        assert_eq!(error.to_string(), "Cargo.toml contains no certificate");
        let error = certificates(Path::new("missing.pem")).unwrap_err();
        assert_eq!(error.to_string(), "cannot read missing.pem");
    }
}
