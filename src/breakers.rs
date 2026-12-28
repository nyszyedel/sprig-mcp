use serde_json::Value;

use crate::actuator::Actuator;

/// Circuit breakers of Resilience4j: which ones reject calls, and because of which error.
pub async fn describe(actuator: &Actuator, query: Option<&str>) -> Result<String, String> {
    let breakers = fetch(actuator).await?;
    let events = events(actuator).await;
    Ok(summarize(&breakers, &events, query))
}

pub async fn fetch(actuator: &Actuator) -> Result<Value, String> {
    actuator
        .get("circuitbreakers")
        .await
        .map_err(|error| format!("{error:#}"))
}

/// The events only add the reason, so nothing is lost if they are not exposed.
pub async fn events(actuator: &Actuator) -> Value {
    actuator
        .get("circuitbreakerevents")
        .await
        .unwrap_or_default()
}

fn summarize(breakers: &Value, events: &Value, query: Option<&str>) -> String {
    let needle = query.unwrap_or_default().to_lowercase();
    let mut found: Vec<_> = all(breakers)
        .filter(|(name, _)| name.to_lowercase().contains(&needle))
        .collect();
    if found.is_empty() {
        return match query {
            Some(query) => format!("No circuit breaker contains '{query}'."),
            None => {
                "The application has no circuit breakers. One that is not in the configuration appears with its first call."
                    .to_owned()
            }
        };
    }
    found.sort_by_key(|(_, breaker)| !rejects(breaker));
    found
        .into_iter()
        .map(|(name, breaker)| line(name, breaker, events))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Circuit breakers that reject calls. The health endpoint calls the application UP in spite of them.
pub fn problems(breakers: &Value, events: &Value) -> Vec<String> {
    all(breakers)
        .filter(|(_, breaker)| rejects(breaker))
        .map(|(name, breaker)| line(name, breaker, events))
        .collect()
}

fn all(breakers: &Value) -> impl Iterator<Item = (&str, &Value)> {
    breakers["circuitBreakers"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(name, breaker)| (name.as_str(), breaker))
}

fn rejects(breaker: &Value) -> bool {
    matches!(breaker["state"].as_str(), Some("OPEN" | "FORCED_OPEN"))
}

fn line(name: &str, breaker: &Value, events: &Value) -> String {
    let state = breaker["state"].as_str().unwrap_or("?");
    let mut line = format!("{name}: {state}");
    match state {
        "OPEN" => line.push_str(", rejects every call without trying"),
        "FORCED_OPEN" => line.push_str(", was opened by hand and rejects every call"),
        "HALF_OPEN" => line.push_str(", lets a few calls through to see whether they work again"),
        "DISABLED" | "METRICS_ONLY" => line.push_str(", never rejects a call"),
        _ => {}
    }
    if rejects(breaker)
        && let Some(time) = last(events, name, |event| {
            event["stateTransition"].as_str().is_some_and(|transition| {
                transition.ends_with("_TO_OPEN") || transition.ends_with("_TO_FORCED_OPEN")
            })
        })
        .and_then(|event| event["creationTime"].as_str())
    {
        line.push_str(&format!(", since {}", without_zone(time)));
    }
    let count = |key: &str| breaker[key].as_u64().unwrap_or_default();
    let calls = count("bufferedCalls");
    if calls > 0 {
        line.push_str(&format!(
            "; {} of the last {calls} calls failed",
            count("failedCalls")
        ));
        if count("slowCalls") > 0 {
            line.push_str(&format!(", {} were slow", count("slowCalls")));
        }
        line.push_str(&limits(breaker));
    } else {
        line.push_str("; no calls yet");
    }
    if count("notPermittedCalls") > 0 {
        line.push_str(&format!(", {} rejected", count("notPermittedCalls")));
    }
    if let Some(error) = last(events, name, |event| event["type"] == "ERROR")
        .and_then(|event| event["errorMessage"].as_str())
    {
        line.push_str(&format!("; last error {error}"));
    }
    line
}

fn limits(breaker: &Value) -> String {
    let limit = |key: &str| breaker[key].as_str().filter(|limit| *limit != "100.0%");
    match (
        limit("failureRateThreshold"),
        limit("slowCallRateThreshold"),
    ) {
        (Some(failed), Some(slow)) => format!(" (opens at {failed} failed or {slow} slow)"),
        (Some(failed), None) => format!(" (opens at {failed})"),
        (None, Some(slow)) => format!(" (opens at {slow} slow)"),
        (None, None) => String::new(),
    }
}

/// The events are ordered by time, oldest first.
fn last<'a>(events: &'a Value, name: &str, wanted: impl Fn(&Value) -> bool) -> Option<&'a Value> {
    events["circuitBreakerEvents"]
        .as_array()?
        .iter()
        .rev()
        .find(|event| event["circuitBreakerName"] == name && wanted(event))
}

/// "2026-12-29T00:20:05.790816+01:00[Europe/Vienna]" without the name of the zone.
fn without_zone(time: &str) -> &str {
    time.split('[').next().unwrap_or(time)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn breaker(state: &str, calls: u64, failed: u64, rejected: u64) -> Value {
        json!({
            "failureRate": "100.0%", "slowCallRate": "0.0%",
            "failureRateThreshold": "50.0%", "slowCallRateThreshold": "100.0%",
            "bufferedCalls": calls, "failedCalls": failed, "slowCalls": 0, "slowFailedCalls": 0,
            "notPermittedCalls": rejected, "state": state
        })
    }

    fn breakers() -> Value {
        json!({ "circuitBreakers": {
            "mail": breaker("CLOSED", 0, 0, 0),
            "payments": breaker("OPEN", 5, 5, 2),
        }})
    }

    fn events() -> Value {
        let event = |name: &str, kind: &str, error: Value, transition: Value| {
            json!({
                "circuitBreakerName": name, "type": kind, "errorMessage": error, "stateTransition": transition,
                "creationTime": "2026-12-29T00:20:05.844695+01:00[Europe/Vienna]", "durationInMs": 0
            })
        };
        json!({ "circuitBreakerEvents": [
            event("payments", "ERROR", json!("java.net.ConnectException: Connection refused"), Value::Null),
            event("payments", "STATE_TRANSITION", Value::Null, json!("CLOSED_TO_OPEN")),
            event("payments", "NOT_PERMITTED", Value::Null, Value::Null),
            event("mail", "SUCCESS", Value::Null, Value::Null),
        ]})
    }

    const OPEN: &str = "payments: OPEN, rejects every call without trying, since 2026-12-29T00:20:05.844695+01:00; \
        5 of the last 5 calls failed (opens at 50.0%), 2 rejected; \
        last error java.net.ConnectException: Connection refused";

    #[test]
    fn lists_breakers_that_reject_calls_first() {
        assert_eq!(
            summarize(&breakers(), &events(), None),
            format!("{OPEN}\nmail: CLOSED; no calls yet")
        );
        assert_eq!(
            summarize(&breakers(), &events(), Some("MAIL")),
            "mail: CLOSED; no calls yet"
        );
    }

    #[test]
    fn works_without_events() {
        assert_eq!(
            problems(&breakers(), &Value::Null),
            [
                "payments: OPEN, rejects every call without trying; 5 of the last 5 calls failed (opens at 50.0%), 2 rejected"
            ]
        );
    }

    #[test]
    fn only_breakers_that_reject_calls_are_a_problem() {
        assert_eq!(problems(&breakers(), &events()), [OPEN]);
        let calm = json!({ "circuitBreakers": {
            "a": breaker("HALF_OPEN", 2, 1, 0),
            "b": breaker("DISABLED", 9, 9, 0),
        }});
        assert!(problems(&calm, &events()).is_empty());
    }

    #[test]
    fn says_when_slow_calls_open_a_breaker() {
        let mut slow = breaker("CLOSED", 10, 1, 0);
        slow["slowCalls"] = json!(4);
        slow["slowCallRateThreshold"] = json!("60.0%");
        assert_eq!(
            line("stock", &slow, &Value::Null),
            "stock: CLOSED; 1 of the last 10 calls failed, 4 were slow (opens at 50.0% failed or 60.0% slow)"
        );
    }

    #[test]
    fn says_when_there_are_none() {
        let none = json!({ "circuitBreakers": {} });
        assert!(
            summarize(&none, &Value::Null, None)
                .starts_with("The application has no circuit breakers.")
        );
        assert_eq!(
            summarize(&none, &Value::Null, Some("pay")),
            "No circuit breaker contains 'pay'."
        );
    }
}
