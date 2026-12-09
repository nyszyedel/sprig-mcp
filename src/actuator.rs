use std::fmt;

use anyhow::{Context, Result, anyhow, bail};
use reqwest::{StatusCode, Url, redirect::Policy};
use serde_json::Value;

#[derive(Clone)]
pub enum Auth {
    None,
    Basic { username: String, password: String },
    Bearer(String),
}

impl fmt::Debug for Auth {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::None => formatter.write_str("None"),
            Self::Basic { username, .. } => write!(formatter, "Basic({username}, ***)"),
            Self::Bearer(_) => formatter.write_str("Bearer(***)"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Actuator {
    http: reqwest::Client,
    base_url: String,
    auth: Auth,
}

impl Actuator {
    pub fn new(base_url: &str, auth: Auth) -> Result<Self> {
        Ok(Self {
            http: reqwest::Client::builder()
                .redirect(Policy::none())
                .build()?,
            base_url: base_url.trim_end_matches('/').to_owned(),
            auth,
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
        let request = match &self.auth {
            Auth::None => self.http.get(url.clone()),
            Auth::Basic { username, password } => self
                .http
                .get(url.clone())
                .basic_auth(username, Some(password)),
            Auth::Bearer(token) => self.http.get(url.clone()).bearer_auth(token),
        };
        let response = request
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
                "{url} returned {status}. The Actuator endpoints need authentication: start sprig-mcp with --username and --password, or --token."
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
    use serde_json::json;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{header, method, path},
    };

    use super::*;

    async fn server_expecting(authorization: &str) -> MockServer {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/actuator/health"))
            .and(header("authorization", authorization))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "status": "UP" })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(401))
            .mount(&server)
            .await;
        server
    }

    #[tokio::test]
    async fn sends_basic_authentication() {
        let server = server_expecting("Basic YWRtaW46c2VjcmV0").await;
        let auth = Auth::Basic {
            username: "admin".to_owned(),
            password: "secret".to_owned(),
        };
        let actuator = Actuator::new(&format!("{}/actuator", server.uri()), auth).unwrap();
        assert_eq!(
            actuator.get("health").await.unwrap(),
            json!({ "status": "UP" })
        );
    }

    #[tokio::test]
    async fn sends_bearer_token() {
        let server = server_expecting("Bearer abc.def.ghi").await;
        let auth = Auth::Bearer("abc.def.ghi".to_owned());
        let actuator = Actuator::new(&format!("{}/actuator", server.uri()), auth).unwrap();
        assert_eq!(
            actuator.get("health").await.unwrap(),
            json!({ "status": "UP" })
        );
    }

    #[tokio::test]
    async fn explains_how_to_authenticate_when_rejected() {
        let server = server_expecting("Bearer abc.def.ghi").await;
        let actuator = Actuator::new(&format!("{}/actuator", server.uri()), Auth::None).unwrap();
        let error = actuator.get("health").await.unwrap_err().to_string();
        assert!(error.ends_with(
            "returned 401 Unauthorized. The Actuator endpoints need authentication: start sprig-mcp with --username and --password, or --token."
        ));
    }

    #[test]
    fn does_not_reveal_secrets_in_debug_output() {
        let basic = Auth::Basic {
            username: "admin".to_owned(),
            password: "secret".to_owned(),
        };
        assert_eq!(format!("{basic:?}"), "Basic(admin, ***)");
        assert_eq!(
            format!("{:?}", Auth::Bearer("abc".to_owned())),
            "Bearer(***)"
        );
    }

    #[test]
    fn encodes_path_segments_and_query() {
        let actuator = Actuator::new("http://localhost:8080/actuator/", Auth::None).unwrap();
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
