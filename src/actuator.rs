use anyhow::{Context, Result, bail};
use serde_json::Value;

#[derive(Debug, Clone)]
pub struct Actuator {
    http: reqwest::Client,
    base_url: String,
}

impl Actuator {
    pub fn new(base_url: &str) -> Self {
        Self {
            http: reqwest::Client::new(),
            base_url: base_url.trim_end_matches('/').to_owned(),
        }
    }

    pub async fn get(&self, endpoint: &str) -> Result<Value> {
        let url = format!("{}/{}", self.base_url, endpoint);
        let response = self
            .http
            .get(&url)
            .send()
            .await
            .with_context(|| format!("cannot reach {url}"))?;
        let status = response.status();
        if status == reqwest::StatusCode::NOT_FOUND {
            bail!(
                "{url} returned 404. Is the '{endpoint}' endpoint exposed (management.endpoints.web.exposure.include)?"
            );
        }
        if !status.is_success() && status != reqwest::StatusCode::SERVICE_UNAVAILABLE {
            bail!("{url} returned {status}");
        }
        response
            .json()
            .await
            .with_context(|| format!("{url} did not return JSON"))
    }
}
