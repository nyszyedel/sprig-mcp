use serde_json::Value;

pub fn summarize(caches: &Value, query: Option<&str>) -> String {
    let needle = query.unwrap_or_default().to_lowercase();
    let mut lines: Vec<String> = Vec::new();
    for (manager, content) in caches["cacheManagers"].as_object().into_iter().flatten() {
        let matching: Vec<String> = content["caches"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(name, _)| name.to_lowercase().contains(&needle))
            .map(|(name, cache)| {
                format!(
                    "  {name} ({})",
                    cache["target"].as_str().unwrap_or("unknown store")
                )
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

    use super::*;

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
            summarize(&caches(), None),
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
            summarize(&caches(), Some("Cust")),
            "redisCacheManager:\n  \
             customers (org.springframework.data.redis.cache.DefaultRedisCacheWriter)"
        );
        assert_eq!(
            summarize(&caches(), Some("orders")),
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
            summarize(&json!({ "cacheManagers": {} }), None),
            "The application has no caches."
        );
    }
}
