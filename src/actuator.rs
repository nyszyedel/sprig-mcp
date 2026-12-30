use std::{fmt, time::Duration};

use anyhow::{Context, Result, anyhow, bail};
use reqwest::{Certificate, RequestBuilder, Response, StatusCode, Url, header, redirect::Policy};
use serde_json::Value;

use crate::prometheus;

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
    timeout: Duration,
}

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

impl Actuator {
    #[cfg(test)]
    pub fn new(base_url: &str, auth: Auth) -> Result<Self> {
        Self::trusting(base_url, auth, &[])
    }

    /// Also trusts the given CA certificates, besides those of the operating system.
    pub fn trusting(base_url: &str, auth: Auth, certificates: &[Certificate]) -> Result<Self> {
        let mut client = reqwest::Client::builder().redirect(Policy::none());
        if !certificates.is_empty() {
            client = client.tls_certs_merge(certificates.iter().cloned());
        }
        Ok(Self {
            http: client.build()?,
            base_url: base_url.trim_end_matches('/').to_owned(),
            auth,
            timeout: DEFAULT_TIMEOUT,
        })
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub async fn get(&self, endpoint: &str) -> Result<Value> {
        self.get_with(endpoint, &[], &[]).await
    }

    /// The links to all exposed endpoints.
    pub async fn index(&self) -> Result<Value> {
        let url = Url::parse(&self.base_url)
            .with_context(|| format!("'{}' is not a valid URL", self.base_url))?;
        let request = self.http.get(url.clone());
        let response = self
            .send(request, &url, "discovery", self.timeout)
            .await
            .map_err(|error| {
                if error.to_string().contains("returned 404") {
                    anyhow!("{url} returned 404. Is it the base URL of the Actuator endpoints?")
                } else {
                    error
                }
            })?;
        response
            .json()
            .await
            .with_context(|| format!("{url} did not return JSON"))
    }

    pub async fn get_with(
        &self,
        endpoint: &str,
        path: &[&str],
        query: &[(&str, &str)],
    ) -> Result<Value> {
        let url = self.url(endpoint, path, query)?;
        let response = self
            .send(self.http.get(url.clone()), &url, endpoint, self.timeout)
            .await;
        let response = match response {
            Err(error) if endpoint == "metrics" && error.to_string().contains("returned 404") => {
                return self
                    .prometheus(path.first(), query)
                    .await
                    .unwrap_or(Err(error));
            }
            response => response?,
        };
        response
            .json()
            .await
            .with_context(|| format!("{url} did not return JSON"))
    }

    /// Reads a metric from the endpoint for Prometheus, or nothing if that is not exposed either.
    async fn prometheus(
        &self,
        name: Option<&&str>,
        tags: &[(&str, &str)],
    ) -> Option<Result<Value>> {
        let url = self.url("prometheus", &[], &[]).ok()?;
        let request = self.http.get(url.clone());
        let response = self
            .send(request, &url, "prometheus", self.timeout)
            .await
            .ok()?;
        let text = response.text().await.ok()?;
        Some(match name {
            None => Ok(prometheus::names(&text)),
            Some(name) => prometheus::metric(&text, name, tags)
                .ok_or_else(|| anyhow!("The application has no metric '{name}' with these tags.")),
        })
    }

    /// A response to read in chunks, for endpoints that need longer than the usual timeout.
    pub async fn stream(
        &self,
        endpoint: &str,
        query: &[(&str, &str)],
        timeout: Duration,
    ) -> Result<Response> {
        let url = self.url(endpoint, &[], query)?;
        self.send(self.http.get(url.clone()), &url, endpoint, timeout)
            .await
    }

    /// The last `bytes` of a text endpoint, starting at a full line.
    pub async fn tail(&self, endpoint: &str, bytes: usize) -> Result<String> {
        let url = self.url(endpoint, &[], &[])?;
        let request = self
            .http
            .get(url.clone())
            .header(header::RANGE, format!("bytes=-{bytes}"));
        let response = self.send(request, &url, endpoint, self.timeout).await?;
        if response.status() == StatusCode::RANGE_NOT_SATISFIABLE {
            return Ok(String::new());
        }
        let starts_later = response
            .headers()
            .get(header::CONTENT_RANGE)
            .and_then(|range| range.to_str().ok())
            .is_some_and(|range| !range.starts_with("bytes 0-"));
        let text = response
            .text()
            .await
            .with_context(|| format!("could not read {url}"))?;
        Ok(match text.split_once('\n') {
            Some((_, rest)) if starts_later => rest.to_owned(),
            _ => text,
        })
    }

    pub async fn post(&self, endpoint: &str, path: &[&str], body: &Value) -> Result<()> {
        let url = self.url(endpoint, path, &[])?;
        self.change(self.http.post(url.clone()).json(body), &url, endpoint)
            .await?;
        Ok(())
    }

    /// Triggers an operation that takes no input and returns its result.
    pub async fn trigger(&self, endpoint: &str) -> Result<Value> {
        let url = self.url(endpoint, &[], &[])?;
        self.change(self.http.post(url.clone()), &url, endpoint)
            .await?
            .json()
            .await
            .with_context(|| format!("{url} did not return JSON"))
    }

    pub async fn delete(
        &self,
        endpoint: &str,
        path: &[&str],
        query: &[(&str, &str)],
    ) -> Result<()> {
        let url = self.url(endpoint, path, query)?;
        self.change(self.http.delete(url.clone()), &url, endpoint)
            .await?;
        Ok(())
    }

    async fn change(&self, request: RequestBuilder, url: &Url, endpoint: &str) -> Result<Response> {
        self.send(request, url, endpoint, self.timeout).await.map_err(|error| {
            if error.to_string().contains("need authentication") {
                error.context(format!(
                    "Spring Security rejected the change to {url}. Besides authentication, POST and DELETE requests need CSRF protection disabled for the Actuator endpoints, e.g. csrf.ignoringRequestMatchers(EndpointRequest.toAnyEndpoint())"
                ))
            } else {
                error
            }
        })
    }

    async fn send(
        &self,
        request: RequestBuilder,
        url: &Url,
        endpoint: &str,
        timeout: Duration,
    ) -> Result<Response> {
        let request = match &self.auth {
            Auth::None => request,
            Auth::Basic { username, password } => request.basic_auth(username, Some(password)),
            Auth::Bearer(token) => request.bearer_auth(token),
        };
        let response = request.timeout(timeout).send().await.map_err(|error| {
            let problem = if error.is_timeout() {
                format!("{url} did not answer within {} s", timeout.as_secs())
            } else {
                format!("cannot reach {url}")
            };
            let error = anyhow!(error);
            let untrusted = format!("{error:#}").contains("certificate");
            let error = error.context(problem);
            if untrusted {
                error.context(
                    "The certificate is not trusted, pass the CA certificate with --ca-cert",
                )
            } else {
                error
            }
        })?;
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
        if !status.is_success()
            && status != StatusCode::SERVICE_UNAVAILABLE
            && status != StatusCode::RANGE_NOT_SATISFIABLE
        {
            bail!("{url} returned {status}");
        }
        Ok(response)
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

    #[tokio::test]
    async fn posts_json_body() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/actuator/loggers/com.example"))
            .and(wiremock::matchers::body_json(
                json!({ "configuredLevel": "DEBUG" }),
            ))
            .respond_with(ResponseTemplate::new(204))
            .expect(1)
            .mount(&server)
            .await;
        let actuator = Actuator::new(&format!("{}/actuator", server.uri()), Auth::None).unwrap();
        actuator
            .post(
                "loggers",
                &["com.example"],
                &json!({ "configuredLevel": "DEBUG" }),
            )
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn sends_delete_requests_with_query() {
        let server = MockServer::start().await;
        Mock::given(method("DELETE"))
            .and(path("/actuator/caches/countries"))
            .and(wiremock::matchers::query_param(
                "cacheManager",
                "cacheManager",
            ))
            .respond_with(ResponseTemplate::new(204))
            .expect(1)
            .mount(&server)
            .await;
        let actuator = Actuator::new(&format!("{}/actuator", server.uri()), Auth::None).unwrap();
        actuator
            .delete(
                "caches",
                &["countries"],
                &[("cacheManager", "cacheManager")],
            )
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn explains_csrf_when_a_change_is_rejected() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(403))
            .mount(&server)
            .await;
        let actuator = Actuator::new(&format!("{}/actuator", server.uri()), Auth::None).unwrap();
        let error = actuator
            .post("loggers", &["com.example"], &json!({}))
            .await
            .unwrap_err();
        assert!(
            format!("{error:#}").contains("POST and DELETE requests need CSRF protection disabled")
        );
    }

    #[tokio::test]
    async fn returns_the_body_of_a_service_unavailable_response() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(503).set_body_json(json!({ "status": "DOWN" })))
            .mount(&server)
            .await;
        let actuator = Actuator::new(&format!("{}/actuator", server.uri()), Auth::None).unwrap();
        assert_eq!(
            actuator.get("health").await.unwrap(),
            json!({ "status": "DOWN" })
        );
    }

    #[tokio::test]
    async fn explains_how_to_expose_a_missing_endpoint() {
        let server = MockServer::start().await;
        let actuator = Actuator::new(&format!("{}/actuator", server.uri()), Auth::None).unwrap();
        let error = actuator.get("beans").await.unwrap_err();
        assert!(
            error
                .to_string()
                .contains("management.endpoints.web.exposure.include")
        );
    }

    #[tokio::test]
    async fn reports_server_errors() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(500))
            .mount(&server)
            .await;
        let actuator = Actuator::new(&format!("{}/actuator", server.uri()), Auth::None).unwrap();
        let error = actuator.get("health").await.unwrap_err();
        assert!(
            error
                .to_string()
                .ends_with("returned 500 Internal Server Error")
        );
    }

    #[tokio::test]
    async fn rejects_responses_that_are_not_json() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_string("<html></html>"))
            .mount(&server)
            .await;
        let actuator = Actuator::new(&format!("{}/actuator", server.uri()), Auth::None).unwrap();
        let error = actuator.get("health").await.unwrap_err();
        assert!(error.to_string().ends_with("did not return JSON"));
    }

    #[tokio::test]
    async fn reports_an_unreachable_application() {
        let actuator = Actuator::new("http://127.0.0.1:9/actuator", Auth::None).unwrap();
        let error = actuator.get("health").await.unwrap_err();
        assert!(error.to_string().starts_with("cannot reach"));
    }

    #[test]
    fn rejects_invalid_base_urls() {
        let actuator = Actuator::new("localhost:8080", Auth::None).unwrap();
        assert!(actuator.url("health", &[], &[]).is_err());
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
        assert_eq!(format!("{:?}", Auth::None), "None");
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

    async fn tail_of(response: ResponseTemplate) -> String {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/actuator/logfile"))
            .and(header("range", "bytes=-20"))
            .respond_with(response)
            .mount(&server)
            .await;
        Actuator::new(&format!("{}/actuator", server.uri()), Auth::None)
            .unwrap()
            .tail("logfile", 20)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn drops_the_cut_first_line_of_a_tail() {
        let part = |range: &str| {
            ResponseTemplate::new(206)
                .insert_header("content-range", range)
                .set_body_string("rst\nsecond\nthird\n")
        };
        assert_eq!(tail_of(part("bytes 80-97/98")).await, "second\nthird\n");
        assert_eq!(tail_of(part("bytes 0-17/18")).await, "rst\nsecond\nthird\n");
    }

    #[tokio::test]
    async fn treats_an_unsatisfiable_range_as_an_empty_file() {
        assert_eq!(tail_of(ResponseTemplate::new(416)).await, "");
    }

    #[tokio::test]
    async fn gives_up_when_the_application_hangs() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_secs(5)))
            .mount(&server)
            .await;
        let actuator = Actuator::new(&format!("{}/actuator", server.uri()), Auth::None)
            .unwrap()
            .with_timeout(Duration::from_secs(1));
        let error = actuator.get("health").await.unwrap_err();
        assert!(error.to_string().ends_with("did not answer within 1 s"));
    }

    #[tokio::test]
    async fn reads_the_index_without_a_trailing_slash() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/actuator"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "_links": {} })))
            .mount(&server)
            .await;
        let index = async |base: &str| {
            Actuator::new(&format!("{}{base}", server.uri()), Auth::None)
                .unwrap()
                .index()
                .await
        };
        assert_eq!(index("/actuator/").await.unwrap(), json!({ "_links": {} }));
        assert!(
            index("/api")
                .await
                .unwrap_err()
                .to_string()
                .ends_with("Is it the base URL of the Actuator endpoints?")
        );
    }

    #[tokio::test]
    async fn reads_metrics_from_prometheus_if_only_that_is_exposed() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/actuator/prometheus"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_string("# TYPE jvm_gc_overhead gauge\njvm_gc_overhead 0.25\n"),
            )
            .mount(&server)
            .await;
        let actuator = Actuator::new(&format!("{}/actuator", server.uri()), Auth::None).unwrap();
        assert_eq!(
            actuator.get("metrics").await.unwrap(),
            json!({ "names": ["jvm.gc.overhead"] })
        );
        let metric = actuator
            .get_with("metrics", &["jvm.gc.overhead"], &[])
            .await;
        assert_eq!(metric.unwrap()["measurements"][0]["value"], 0.25);
        let missing = actuator.get_with("metrics", &["jvm.gc"], &[]).await;
        assert_eq!(
            missing.unwrap_err().to_string(),
            "The application has no metric 'jvm.gc' with these tags."
        );
        let other = actuator.get("beans").await.unwrap_err().to_string();
        assert!(other.contains("Is the 'beans' endpoint exposed"));
    }
}
