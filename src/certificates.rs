use serde_json::Value;

use crate::{actuator::Actuator, metrics};

const DAY: f64 = 86400.0;
/// The time Spring Boot warns before a certificate expires.
const LIMIT_DAYS: f64 = 14.0;

/// Certificates of the key stores that have expired or will soon. Actuator adds up the values of all chains that match,
/// so each chain needs its own request.
pub async fn problems(actuator: &Actuator) -> Result<Vec<String>, String> {
    let expiry = async |tags: &[(&str, &str)]| {
        actuator
            .get_with("metrics", &["ssl.chain.expiry"], tags)
            .await
            .map_err(|error| format!("{error:#}"))
    };
    let all = expiry(&[]).await?;
    let own = metrics::tag_values(&all, "source")
        .iter()
        .any(|source| source == "keystore")
        .then_some(("tag", "source:keystore"));
    let mut problems = Vec::new();
    for bundle in metrics::tag_values(&all, "bundle") {
        let tag = format!("bundle:{bundle}");
        let mut tags = vec![("tag", tag.as_str())];
        tags.extend(own);
        // A bundle with only a trust store has no such meter.
        let Ok(chains) = expiry(&tags).await else {
            continue;
        };
        let names = metrics::tag_values(&chains, "chain");
        for chain in &names {
            let tag = format!("chain:{chain}");
            let mut tags = tags.clone();
            tags.push(("tag", &tag));
            let metric = expiry(&tags).await?;
            let seconds = metric["measurements"][0]["value"].as_f64();
            problems.extend(seconds.and_then(|seconds| problem(&bundle, chain, seconds)));
        }
        if names.is_empty() {
            let seconds = chains["measurements"][0]["value"].as_f64();
            problems.extend(seconds.and_then(|seconds| problem(&bundle, &bundle, seconds)));
        }
    }
    Ok(problems)
}

fn problem(bundle: &str, chain: &str, seconds: f64) -> Option<String> {
    let days = seconds / DAY;
    let when = if days <= 0.0 {
        format!("expired {}", in_days(-days, " ago"))
    } else if days < LIMIT_DAYS {
        format!("expires in {}", in_days(days, ""))
    } else {
        return None;
    };
    Some(format!(
        "certificate {chain} of the SSL bundle {bundle} {when}"
    ))
}

fn in_days(days: f64, suffix: &str) -> String {
    match days.floor() {
        0.0 => format!("less than a day{suffix}"),
        1.0 => format!("1 day{suffix}"),
        days => format!("{days} days{suffix}"),
    }
}

/// Describes the details of the health component `ssl`, which are very long as JSON.
pub fn health_details(details: &Value) -> Option<String> {
    let valid = details["validChains"].as_array()?;
    let mut parts = Vec::new();
    for (title, key) in [
        ("not valid", "invalidChains"),
        ("expires soon", "expiringChains"),
    ] {
        for chain in details[key].as_array().into_iter().flatten() {
            parts.push(format!("{title}: {}", describe(chain)));
        }
    }
    parts.push(format!("valid chains: {}", valid.len()));
    Some(parts.join(", "))
}

/// Describes the part `ssl` of the info endpoint, one line for each chain of a key store.
pub fn info_lines(ssl: &Value) -> Option<Vec<String>> {
    let mut lines = Vec::new();
    for bundle in ssl["bundles"].as_array()? {
        let name = bundle["name"].as_str().unwrap_or("?");
        for chain in bundle["certificateChains"].as_array().into_iter().flatten() {
            lines.push(format!("ssl.{name}: {}", describe(chain)));
        }
        let trusted = bundle["trustStoreCertificateChains"]
            .as_array()
            .map_or(0, Vec::len);
        if trusted > 0 {
            lines.push(format!("ssl.{name}: trusted certificates: {trusted}"));
        }
    }
    Some(lines)
}

/// The chain ends with its first certificate that expires.
fn describe(chain: &Value) -> String {
    let certificates = chain["certificates"].as_array();
    let subject = certificates
        .and_then(|certificates| certificates.first())
        .and_then(|certificate| certificate["subject"].as_str())
        .or(chain["alias"].as_str())
        .unwrap_or("?");
    let end = certificates
        .into_iter()
        .flatten()
        .filter_map(|certificate| certificate["validityEnds"].as_str())
        .min();
    match end {
        Some(end) => format!("{subject} until {}", end.get(..10).unwrap_or(end)),
        None => subject.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{method, path, query_param},
    };

    use super::*;
    use crate::actuator::Auth;

    fn chain(name: &str, ends: &[&str]) -> Value {
        let certificates: Vec<Value> = ends
            .iter()
            .map(|end| json!({ "subject": format!("CN={name}"), "validityEnds": end }))
            .collect();
        json!({ "alias": name, "certificates": certificates })
    }

    #[test]
    fn reports_certificates_that_expire_within_two_weeks() {
        assert_eq!(
            problem("web", "shop", 431_991.0).unwrap(),
            "certificate shop of the SSL bundle web expires in 4 days"
        );
        assert_eq!(
            problem("web", "shop", 3600.0).unwrap(),
            "certificate shop of the SSL bundle web expires in less than a day"
        );
        assert_eq!(
            problem("web", "shop", -1.5 * DAY).unwrap(),
            "certificate shop of the SSL bundle web expired 1 day ago"
        );
        assert_eq!(problem("web", "shop", 14.0 * DAY), None);
    }

    #[test]
    fn shortens_the_health_details() {
        let details = json!({
            "invalidChains": [chain("old", &["2026-12-08T21:00:46Z"])],
            "expiringChains": [chain("soon", &["2028-01-01T00:00:00Z", "2027-01-02T21:00:46Z"])],
            "validChains": [chain("good", &["2027-10-24T21:00:46Z"]), chain("soon", &["2027-01-02T21:00:46Z"])]
        });
        assert_eq!(
            health_details(&details).unwrap(),
            "not valid: CN=old until 2026-12-08, expires soon: CN=soon until 2027-01-02, valid chains: 2"
        );
        assert_eq!(health_details(&json!({ "free": 1 })), None);
    }

    #[test]
    fn lists_the_certificates_of_the_info_endpoint() {
        let ssl = json!({ "bundles": [{
            "name": "web",
            "certificateChains": [chain("shop", &["2027-01-02T21:00:46Z"])],
            "trustStoreCertificateChains": [chain("ca", &["2030-01-01T00:00:00Z"])]
        }] });
        assert_eq!(
            info_lines(&ssl).unwrap(),
            [
                "ssl.web: CN=shop until 2027-01-02",
                "ssl.web: trusted certificates: 1"
            ]
        );
    }

    /// Together the two chains look valid, because Actuator returns the sum of their seconds.
    #[tokio::test]
    async fn asks_for_every_chain_on_its_own() {
        let server = MockServer::start().await;
        let metric = |seconds: f64, chains: Value| {
            ResponseTemplate::new(200).set_body_json(json!({
                "measurements": [{ "statistic": "VALUE", "value": seconds }],
                "availableTags": [
                    { "tag": "bundle", "values": ["web"] },
                    { "tag": "source", "values": ["keystore", "truststore"] },
                    { "tag": "chain", "values": chains }
                ]
            }))
        };
        for (name, days) in [("old", -20.0), ("good", 300.0)] {
            Mock::given(method("GET"))
                .and(path("/metrics/ssl.chain.expiry"))
                .and(query_param("tag", "bundle:web"))
                .and(query_param("tag", "source:keystore"))
                .and(query_param("tag", format!("chain:{name}")))
                .respond_with(metric(days * DAY, json!([])))
                .with_priority(1)
                .mount(&server)
                .await;
        }
        Mock::given(path("/metrics/ssl.chain.expiry"))
            .respond_with(metric(280.0 * DAY, json!(["good", "old"])))
            .mount(&server)
            .await;
        let actuator = Actuator::new(&server.uri(), Auth::None).unwrap();
        assert_eq!(
            problems(&actuator).await.unwrap(),
            ["certificate old of the SSL bundle web expired 20 days ago"]
        );
    }
}
