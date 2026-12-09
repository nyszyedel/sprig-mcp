use anyhow::{Context, Result, anyhow, bail};
use reqwest::{StatusCode, Url, redirect::Policy};
use serde_json::Value;

#[derive(Debug, Clone)]
pub struct Actuator {
    http: reqwest::Client,
    base_url: String,
}

impl Actuator {
    pub fn new(base_url: &str) -> Result<Self> {
        Ok(Self {
            http: reqwest::Client::builder()
                .redirect(Policy::none())
                .build()?,
            base_url: base_url.trim_end_matches('/').to_owned(),
        })
    }

    pub async fn get(&self, endpoint: &str) -> Result<Value> {
        self.get_with(endpoint, &[], &[]).await
    }

    pub async fn get_with(
        &self,
        endpoint: &str,
        path: &[&str],
        query: &[(&str, &str)],
    ) -> Result<Value> {
        let url = self.url(endpoint, path, query)?;
        let response = self
            .http
            .get(url.clone())
            .send()
            .await
            .with_context(|| format!("cannot reach {url}"))?;
        let status = response.status();
        if status == StatusCode::NOT_FOUND {
            bail!(
                "{url} returned 404. Is the '{endpoint}' endpoint exposed (management.endpoints.web.exposure.include)?"
            );
        }
        if status.is_redirection()
            || status == StatusCode::UNAUTHORIZED
            || status == StatusCode::FORBIDDEN
        {
            bail!(
                "{url} returned {status}. The Actuator endpoints need authentication, which sprig-mcp does not support yet."
            );
        }
        if !status.is_success() && status != StatusCode::SERVICE_UNAVAILABLE {
            bail!("{url} returned {status}");
        }
        response
            .json()
            .await
            .with_context(|| format!("{url} did not return JSON"))
    }

    fn url(&self, endpoint: &str, path: &[&str], query: &[(&str, &str)]) -> Result<Url> {
        let mut url = Url::parse(&self.base_url)
            .with_context(|| format!("'{}' is not a valid URL", self.base_url))?;
        url.path_segments_mut()
            .map_err(|()| anyhow!("'{}' cannot have a path", self.base_url))?
            .push(endpoint)
            .extend(path);
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        Ok(url)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_path_segments_and_query() {
        let actuator = Actuator::new("http://localhost:8080/actuator/").unwrap();
        let url = actuator
            .url(
                "securityfilterchains",
                &["api", "orders", "a b"],
                &[("roles", "USER,ADMIN")],
            )
            .unwrap();
        assert_eq!(
            url.as_str(),
            "http://localhost:8080/actuator/securityfilterchains/api/orders/a%20b?roles=USER%2CADMIN"
        );
    }
}
