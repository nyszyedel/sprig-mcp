use std::collections::HashMap;

use serde_json::Value;

use crate::{actuator::Actuator, metrics};

/// More caches would take too many requests, a query narrows them down.
const MEASURED: usize = 30;

/// How often a cache had a value, by cache manager and cache.
type Usage = HashMap<(String, String), String>;

/// Lists the caches and, if they record statistics, how often they are used.
pub async fn list(actuator: &Actuator, query: Option<&str>) -> Result<String, String> {
    let caches = actuator
        .get("caches")
        .await
        .map_err(|error| format!("{error:#}"))?;
    let usage = usage(actuator, &caches, query).await;
    Ok(summarize(&caches, query, &usage))
}

async fn usage(actuator: &Actuator, caches: &Value, query: Option<&str>) -> Usage {
    let mut usage = Usage::new();
    let recorded = match actuator.get_with("metrics", &["cache.gets"], &[]).await {
        Ok(gets) => metrics::tag_values(&gets, "cache"),
        Err(_) => return usage,
    };
    let needle = query.unwrap_or_default().to_lowercase();
    let mut measured = Vec::new();
    for (manager, content) in caches["cacheManagers"].as_object().into_iter().flatten() {
        for (name, _) in content["caches"].as_object().into_iter().flatten() {
            if name.to_lowercase().contains(&needle) && recorded.contains(name) {
                measured.push((manager.clone(), name.clone()));
            }
        }
    }
    measured.truncate(MEASURED);
    for (manager, name) in measured {
        let cache = format!("cache:{name}");
        let tagged = format!("cache.manager:{}", manager_tag(&manager));
        let count = async |result: &str| {
            let tags = [("tag", cache.as_str()), ("tag", &tagged), ("tag", result)];
            let gets = actuator.get_with("metrics", &["cache.gets"], &tags).await;
            gets.ok().and_then(|gets| metrics::value(&gets, "COUNT"))
        };
        if let (Some(hits), Some(misses)) = tokio::join!(count("result:hit"), count("result:miss"))
        {
            usage.insert((manager, name), describe(hits, misses));
        }
    }
    usage
}

/// Spring Boot shortens the name of the bean for its metrics, "redisCacheManager" becomes "redis".
fn manager_tag(bean: &str) -> &str {
    const SUFFIX: &str = "cachemanager";
    match bean.len().checked_sub(SUFFIX.len()) {
        Some(end) if end > 0 && bean.to_lowercase().ends_with(SUFFIX) => &bean[..end],
        _ => bean,
    }
}

fn describe(hits: f64, misses: f64) -> String {
    let gets = hits + misses;
    if gets == 0.0 {
        return "not used since the start".to_owned();
    }
    format!("{:.0} % hits of {gets} reads", hits / gets * 100.0)
}

fn summarize(caches: &Value, query: Option<&str>, usage: &Usage) -> String {
    let needle = query.unwrap_or_default().to_lowercase();
    let mut lines: Vec<String> = Vec::new();
    for (manager, content) in caches["cacheManagers"].as_object().into_iter().flatten() {
        let matching: Vec<String> = content["caches"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(name, _)| name.to_lowercase().contains(&needle))
            .map(|(name, cache)| {
                let store = cache["target"].as_str().unwrap_or("unknown store");
                match usage.get(&(manager.clone(), name.clone())) {
                    Some(usage) => format!("  {name} ({store}): {usage}"),
                    None => format!("  {name} ({store})"),
                }
            })
            .collect();
        if !matching.is_empty() {
            lines.push(format!("{manager}:"));
            lines.extend(matching);
        }
    }
    if lines.is_empty() {
        return match query {
            Some(query) => format!("No cache name contains '{query}'."),
            None => "The application has no caches.".to_owned(),
        };
    }
    lines.join("\n")
}

pub fn managers_of<'a>(caches: &'a Value, name: &str) -> Vec<&'a str> {
    caches["cacheManagers"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, content)| content["caches"].get(name).is_some())
        .map(|(manager, _)| manager.as_str())
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{path, query_param},
    };

    use super::*;
    use crate::actuator::Auth;

    fn caches() -> Value {
        json!({
            "cacheManagers": {
                "cacheManager": {
                    "caches": {
                        "countries": { "target": "java.util.concurrent.ConcurrentHashMap" },
                        "cities": { "target": "java.util.concurrent.ConcurrentHashMap" }
                    }
                },
                "redisCacheManager": {
                    "caches": {
                        "customers": { "target": "org.springframework.data.redis.cache.DefaultRedisCacheWriter" }
                    }
                }
            }
        })
    }

    #[test]
    fn lists_caches_by_cache_manager() {
        assert_eq!(
            summarize(&caches(), None, &Usage::new()),
            "cacheManager:\n  \
             cities (java.util.concurrent.ConcurrentHashMap)\n  \
             countries (java.util.concurrent.ConcurrentHashMap)\n\
             redisCacheManager:\n  \
             customers (org.springframework.data.redis.cache.DefaultRedisCacheWriter)"
        );
    }

    #[test]
    fn filters_by_cache_name() {
        assert_eq!(
            summarize(&caches(), Some("Cust"), &Usage::new()),
            "redisCacheManager:\n  \
             customers (org.springframework.data.redis.cache.DefaultRedisCacheWriter)"
        );
        assert_eq!(
            summarize(&caches(), Some("orders"), &Usage::new()),
            "No cache name contains 'orders'."
        );
    }

    #[test]
    fn finds_the_cache_managers_of_a_cache() {
        assert_eq!(managers_of(&caches(), "customers"), ["redisCacheManager"]);
        assert!(managers_of(&caches(), "orders").is_empty());
    }

    #[test]
    fn reports_an_application_without_caches() {
        assert_eq!(
            summarize(&json!({ "cacheManagers": {} }), None, &Usage::new()),
            "The application has no caches."
        );
    }

    #[tokio::test]
    async fn shows_how_often_a_cache_had_the_value() {
        let server = MockServer::start().await;
        let gets = |count: f64| {
            let body = json!({
                "measurements": [{ "statistic": "COUNT", "value": count }],
                "availableTags": [{ "tag": "cache", "values": ["customers"] }]
            });
            ResponseTemplate::new(200).set_body_json(body)
        };
        Mock::given(path("/actuator/caches"))
            .respond_with(ResponseTemplate::new(200).set_body_json(caches()))
            .mount(&server)
            .await;
        for (result, count) in [("result:hit", 30.0), ("result:miss", 10.0)] {
            Mock::given(path("/actuator/metrics/cache.gets"))
                .and(query_param("tag", "cache.manager:redis"))
                .and(query_param("tag", result))
                .respond_with(gets(count))
                .mount(&server)
                .await;
        }
        Mock::given(path("/actuator/metrics/cache.gets"))
            .respond_with(gets(40.0))
            .mount(&server)
            .await;
        let url = format!("{}/actuator", server.uri());
        let actuator = Actuator::new(&url, Auth::None).unwrap();
        assert_eq!(
            list(&actuator, Some("c")).await.unwrap(),
            "cacheManager:\n  \
             cities (java.util.concurrent.ConcurrentHashMap)\n  \
             countries (java.util.concurrent.ConcurrentHashMap)\n\
             redisCacheManager:\n  \
             customers (org.springframework.data.redis.cache.DefaultRedisCacheWriter): 75 % hits of 40 reads"
        );
    }

    #[test]
    fn shortens_the_cache_manager_like_spring_boot() {
        assert_eq!(manager_tag("redisCacheManager"), "redis");
        assert_eq!(manager_tag("cacheManager"), "cacheManager");
        assert_eq!(manager_tag("local"), "local");
    }

    #[test]
    fn tells_when_nobody_uses_a_cache() {
        assert_eq!(describe(0.0, 0.0), "not used since the start");
    }
}
