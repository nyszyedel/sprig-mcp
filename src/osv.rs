use std::{collections::BTreeMap, time::Duration};

use anyhow::{Context, Result};
use reqwest::Client;
use serde_json::{Value, json};
use tokio::task::JoinSet;

use crate::dependencies::Library;

pub const URL: &str = "https://api.osv.dev";
const TIMEOUT: Duration = Duration::from_secs(30);
/// Most packages the API accepts in one request.
const BATCH: usize = 1000;
const LIMIT: usize = 40;
const SEVERITIES: [&str; 4] = ["CRITICAL", "HIGH", "MODERATE", "LOW"];

/// Client of osv.dev, the open vulnerability database.
#[derive(Debug, Clone)]
pub struct Osv {
    http: Client,
    url: String,
}

impl Osv {
    pub fn new(url: &str) -> Self {
        Self {
            http: Client::new(),
            url: url.to_owned(),
        }
    }

    /// Known vulnerabilities of the libraries, the most severe first.
    pub async fn report(&self, libraries: &[Library]) -> Result<String> {
        let affected = self.affected(libraries).await?;
        let mut details = JoinSet::new();
        for id in affected.keys() {
            let (osv, id) = (self.clone(), id.clone());
            details.spawn(async move { osv.vulnerability(&id).await });
        }
        let mut found = Vec::new();
        while let Some(vulnerability) = details.join_next().await {
            let vulnerability = vulnerability??;
            if vulnerability["withdrawn"].is_string() {
                continue;
            }
            let id = vulnerability["id"].as_str().unwrap_or_default();
            for library in affected.get(id).into_iter().flatten() {
                found.push((severity(&vulnerability), describe(&vulnerability, library)));
            }
        }
        if found.is_empty() {
            return Ok(format!(
                "osv.dev knows no vulnerability of the {} libraries.",
                libraries.len()
            ));
        }
        found.sort();
        let total = found.len();
        let mut lines = vec![format!(
            "{total} known vulnerabilities in {} libraries:",
            libraries.len()
        )];
        lines.extend(found.into_iter().take(LIMIT).map(|(_, line)| line));
        if total > LIMIT {
            lines.push(format!("... and {} less severe ones.", total - LIMIT));
        }
        Ok(lines.join("\n"))
    }

    async fn affected<'a>(
        &self,
        libraries: &'a [Library],
    ) -> Result<BTreeMap<String, Vec<&'a Library>>> {
        let mut affected: BTreeMap<String, Vec<&Library>> = BTreeMap::new();
        for batch in libraries.chunks(BATCH) {
            let queries: Vec<Value> = batch
                .iter()
                .map(|library| json!({ "package": { "purl": library.purl } }))
                .collect();
            let answer = self
                .send(
                    self.http
                        .post(format!("{}/v1/querybatch", self.url))
                        .json(&json!({ "queries": queries })),
                )
                .await?;
            let results = answer["results"].as_array().into_iter().flatten();
            for (library, result) in batch.iter().zip(results) {
                for vulnerability in result["vulns"].as_array().into_iter().flatten() {
                    let id = vulnerability["id"].as_str().unwrap_or_default().to_owned();
                    affected.entry(id).or_default().push(library);
                }
            }
        }
        Ok(affected)
    }

    async fn vulnerability(&self, id: &str) -> Result<Value> {
        self.send(self.http.get(format!("{}/v1/vulns/{id}", self.url)))
            .await
    }

    async fn send(&self, request: reqwest::RequestBuilder) -> Result<Value> {
        request
            .timeout(TIMEOUT)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .context("osv.dev did not answer")?
            .json()
            .await
            .context("osv.dev did not return JSON")
    }
}

/// Position in the list of severities, so that the most severe sorts first.
fn severity(vulnerability: &Value) -> usize {
    let severity = &vulnerability["database_specific"]["severity"];
    SEVERITIES
        .iter()
        .position(|known| severity == known)
        .unwrap_or(SEVERITIES.len())
}

fn describe(vulnerability: &Value, library: &Library) -> String {
    let id = vulnerability["aliases"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .find(|alias| alias.starts_with("CVE-"))
        .or(vulnerability["id"].as_str())
        .unwrap_or("?");
    let severity = SEVERITIES
        .get(severity(vulnerability))
        .unwrap_or(&"UNKNOWN");
    let summary = vulnerability["summary"].as_str().unwrap_or("no summary");
    let fixed = fixed_versions(vulnerability, library);
    let fix = if fixed.is_empty() {
        "no fixed version known".to_owned()
    } else {
        format!("fixed in {}", fixed.join(", "))
    };
    format!("{severity} {id} in {library}: {summary}, {fix}")
}

fn fixed_versions<'a>(vulnerability: &'a Value, library: &Library) -> Vec<&'a str> {
    let ranges = |only_this_version: bool| {
        let mut versions: Vec<&str> = vulnerability["affected"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|affected| affected["package"]["name"] == library.name.as_str())
            .filter(|affected| {
                let versions = affected["versions"].as_array();
                !only_this_version
                    || versions.is_some_and(|versions| {
                        versions
                            .iter()
                            .any(|version| version == library.version.as_str())
                    })
            })
            .flat_map(|affected| affected["ranges"].as_array().into_iter().flatten())
            .flat_map(|range| range["events"].as_array().into_iter().flatten())
            .filter_map(|event| event["fixed"].as_str())
            .collect();
        versions.dedup();
        versions
    };
    let exact = ranges(true);
    if exact.is_empty() {
        ranges(false)
    } else {
        exact
    }
}

#[cfg(test)]
pub mod tests {
    use wiremock::{Mock, MockServer, ResponseTemplate, matchers::path};

    use super::*;

    fn library(name: &str, version: &str) -> Library {
        Library {
            name: name.to_owned(),
            version: version.to_owned(),
            purl: format!("pkg:maven/{}@{version}", name.replace(':', "/")),
            via: vec!["starter".to_owned()],
        }
    }

    pub async fn database() -> MockServer {
        let server = MockServer::start().await;
        let range = |fixed: &str, versions: &[&str]| {
            json!({
                "package": { "name": "org.example:log" },
                "ranges": [{ "events": [{ "introduced": "0" }, { "fixed": fixed }] }],
                "versions": versions
            })
        };
        for (endpoint, body) in [
            (
                "/v1/querybatch",
                json!({ "results": [{ "vulns": [{ "id": "GHSA-1" }, { "id": "GHSA-2" }, { "id": "GHSA-3" }] }, {}] }),
            ),
            (
                "/v1/vulns/GHSA-3",
                json!({ "id": "GHSA-3", "summary": "Reported by mistake", "withdrawn": "2026-01-01T00:00:00Z" }),
            ),
            (
                "/v1/vulns/GHSA-1",
                json!({
                    "id": "GHSA-1", "summary": "Slow parsing", "database_specific": { "severity": "LOW" }
                }),
            ),
            (
                "/v1/vulns/GHSA-2",
                json!({
                    "id": "GHSA-2", "aliases": ["CVE-2026-1"], "summary": "Code injection",
                    "database_specific": { "severity": "CRITICAL" },
                    "affected": [range("1.9", &["1.8"]), range("2.1", &["2.0"])]
                }),
            ),
        ] {
            Mock::given(path(endpoint))
                .respond_with(ResponseTemplate::new(200).set_body_json(body))
                .mount(&server)
                .await;
        }
        server
    }

    #[tokio::test]
    async fn lists_vulnerabilities_by_severity() {
        let server = database().await;
        let libraries = [library("org.example:log", "2.0"), library("a:b", "1")];
        assert_eq!(
            Osv::new(&server.uri()).report(&libraries).await.unwrap(),
            "2 known vulnerabilities in 2 libraries:\n\
             CRITICAL CVE-2026-1 in org.example:log 2.0 (via starter): Code injection, fixed in 2.1\n\
             LOW GHSA-1 in org.example:log 2.0 (via starter): Slow parsing, no fixed version known"
        );
    }

    #[tokio::test]
    async fn reports_when_nothing_is_known_or_the_service_fails() {
        let server = MockServer::start().await;
        let osv = Osv::new(&server.uri());
        let error = osv.report(&[library("a:b", "1")]).await.unwrap_err();
        assert_eq!(error.to_string(), "osv.dev did not answer");
        Mock::given(path("/v1/querybatch"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "results": [{}] })))
            .mount(&server)
            .await;
        assert_eq!(
            osv.report(&[library("a:b", "1")]).await.unwrap(),
            "osv.dev knows no vulnerability of the 1 libraries."
        );
    }
}
