use std::{
    collections::BTreeMap,
    fs::OpenOptions,
    io::Write,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{actuator::Actuator, config, dependencies, info, mappings, security, server::App};

const BEFORE: &str = "before";
const NOW: &str = "now";

type Compare = fn(&Value, &Value) -> String;

/// What a snapshot keeps: the endpoint with its path, a title and how to compare two of its responses.
const PARTS: [(&str, &str, Compare); 5] = [
    ("info", "Version", |before, now| {
        lines(&info::summarize(before), &info::summarize(now))
    }),
    ("mappings", "Endpoints", |before, now| {
        mappings::compare((BEFORE, before), (NOW, now))
    }),
    ("securityfilterchains", "Security", |before, now| {
        security::compare((BEFORE, before), (NOW, now)).unwrap_or_else(|error| error)
    }),
    ("env", "Configuration", |before, now| {
        config::compare((BEFORE, before), (NOW, now), "")
    }),
    ("sbom/application", "Libraries", |before, now| {
        dependencies::compare((BEFORE, before), (NOW, now), "")
    }),
];

/// The parts of an application that change with a deployment, at one moment.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Snapshot {
    /// Seconds since 1970.
    taken: u64,
    /// Responses of the Actuator by endpoint, without those the application does not expose.
    endpoints: BTreeMap<String, Value>,
}

impl Snapshot {
    pub async fn take(actuator: &Actuator) -> Result<Self> {
        let mut endpoints = BTreeMap::new();
        for (endpoint, _, _) in PARTS {
            let mut path = endpoint.split('/');
            let first = path.next().unwrap_or(endpoint);
            match actuator
                .get_with(first, &path.collect::<Vec<_>>(), &[])
                .await
            {
                Ok(response) => {
                    endpoints.insert(endpoint.to_owned(), response);
                }
                Err(error) if error.to_string().contains("returned 404") => {}
                Err(error) => return Err(error),
            }
        }
        if endpoints.is_empty() {
            bail!(
                "The application exposes none of the endpoints a snapshot needs: {}.",
                PARTS.map(|(endpoint, _, _)| endpoint).join(", ")
            );
        }
        Ok(Self {
            taken: now(),
            endpoints,
        })
    }

    /// What is different in the later snapshot. Parts without a change share the last line.
    pub fn changes(&self, later: &Self) -> String {
        let mut changed = Vec::new();
        let mut same = Vec::new();
        let mut unknown = Vec::new();
        for (endpoint, title, compare) in PARTS {
            match (self.endpoints.get(endpoint), later.endpoints.get(endpoint)) {
                (Some(before), Some(now)) => {
                    // Comparing a response with itself gives the text for "no change".
                    let text = compare(before, now);
                    if text == compare(before, before) {
                        same.push(title);
                    } else {
                        changed.push(format!("{title}\n{text}"));
                    }
                }
                _ => unknown.push(title),
            }
        }
        let age = age(later.taken.saturating_sub(self.taken));
        if changed.is_empty() {
            changed.push(format!("Nothing changed since the snapshot {age} ago."));
        } else {
            changed.insert(0, format!("Changes since the snapshot {age} ago:"));
        }
        if !same.is_empty() {
            changed.push(format!("Unchanged: {}.", same.join(", ")));
        }
        if !unknown.is_empty() {
            changed.push(format!(
                "Not compared, because an endpoint was not exposed: {}.",
                unknown.join(", ")
            ));
        }
        changed.join("\n\n")
    }

    /// Property values can be secrets, so only the owner may read the file.
    fn write(&self, path: &Path) -> Result<()> {
        let mut options = OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options
            .open(path)
            .with_context(|| format!("cannot write {}", path.display()))?;
        file.write_all(&serde_json::to_vec(self)?)?;
        Ok(())
    }

    fn read(path: &Path) -> Result<Self> {
        let text =
            std::fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
        serde_json::from_slice(&text)
            .with_context(|| format!("{} is not a snapshot of sprig-mcp", path.display()))
    }
}

/// Writes the state of the only configured application to a file.
pub async fn save(apps: &[App], path: &Path) -> Result<()> {
    let app = only(apps)?;
    Snapshot::take(&app.actuator).await?.write(path)?;
    println!("Saved the state of {} to {}.", app.url, path.display());
    Ok(())
}

/// Prints what changed in the only configured application since a file was written.
pub async fn print_changes(apps: &[App], path: &Path) -> Result<()> {
    let before = Snapshot::read(path)?;
    let later = Snapshot::take(&only(apps)?.actuator).await?;
    println!("{}", before.changes(&later));
    Ok(())
}

fn only(apps: &[App]) -> Result<&App> {
    match apps {
        [app] => Ok(app),
        _ => bail!("a snapshot holds one application, choose it with --url"),
    }
}

/// Lines that are only in one of two texts, the old ones first.
fn lines(before: &str, now: &str) -> String {
    let missing = |lines: &str, from: &str, sign: &str| {
        let from: Vec<&str> = from.lines().collect();
        lines
            .lines()
            .filter(|line| !from.contains(line))
            .map(|line| format!("{sign} {line}"))
            .collect::<Vec<_>>()
    };
    let mut changes = missing(before, now, "-");
    changes.extend(missing(now, before, "+"));
    changes.join("\n")
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|time| time.as_secs())
        .unwrap_or_default()
}

fn age(seconds: u64) -> String {
    match seconds {
        0..120 => format!("{seconds} seconds"),
        120..7200 => format!("{} minutes", seconds / 60),
        7200..172_800 => format!("{} hours", seconds / 3600),
        _ => format!("{} days", seconds / 86400),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use wiremock::{Mock, MockServer, ResponseTemplate, matchers::path};

    use super::*;
    use crate::actuator::Auth;

    fn snapshot(taken: u64, version: &str, value: &str) -> Snapshot {
        let source = json!({ "name": "application.yaml", "properties": { "pool.size": { "value": value } } });
        Snapshot {
            taken,
            endpoints: BTreeMap::from([
                (
                    "info".to_owned(),
                    json!({ "build": { "version": version, "name": "orders" } }),
                ),
                ("env".to_owned(), json!({ "propertySources": [source] })),
            ]),
        }
    }

    #[test]
    fn shows_what_a_deployment_changed() {
        assert_eq!(
            snapshot(100, "1.0", "10").changes(&snapshot(700, "1.1", "10")),
            "Changes since the snapshot 10 minutes ago:\n\n\
             Version\n- build.version: 1.0\n+ build.version: 1.1\n\n\
             Unchanged: Configuration.\n\n\
             Not compared, because an endpoint was not exposed: Endpoints, Security, Libraries."
        );
        let changes = snapshot(100, "1.0", "10").changes(&snapshot(700, "1.0", "20"));
        assert!(
            changes.contains("Configuration\npool.size\n  before: 10\n  now: 20"),
            "{changes}"
        );
    }

    #[test]
    fn tells_when_nothing_changed() {
        let changes = snapshot(100, "1.0", "10").changes(&snapshot(105, "1.0", "10"));
        assert!(changes.starts_with("Nothing changed since the snapshot 5 seconds ago.\n\nUnchanged: Version, Configuration."), "{changes}");
    }

    #[test]
    fn keeps_a_snapshot_in_a_file_only_the_owner_can_read() {
        let path = std::env::temp_dir().join(format!("sprig-snapshot-{}.json", std::process::id()));
        snapshot(100, "1.0", "10").write(&path).unwrap();
        let read = Snapshot::read(&path);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        std::fs::remove_file(&path).unwrap();
        assert_eq!(read.unwrap().taken, 100);
        let error = Snapshot::read(Path::new("Cargo.toml")).unwrap_err();
        assert_eq!(
            error.to_string(),
            "Cargo.toml is not a snapshot of sprig-mcp"
        );
    }

    #[tokio::test]
    async fn takes_what_the_application_exposes() {
        let server = MockServer::start().await;
        let url = format!("{}/actuator", server.uri());
        let actuator = Actuator::new(&url, Auth::None).unwrap();
        let error = Snapshot::take(&actuator).await.unwrap_err().to_string();
        assert!(error.starts_with("The application exposes none"), "{error}");
        Mock::given(path("/actuator/sbom/application"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "components": [] })))
            .mount(&server)
            .await;
        let snapshot = Snapshot::take(&actuator).await.unwrap();
        assert_eq!(
            Vec::from_iter(snapshot.endpoints.keys()),
            ["sbom/application"]
        );
    }
}
