use serde_json::Value;

const OPEN_ENDPOINTS: usize = 40;
/// Actuator endpoints that reveal secrets or change the application.
const SENSITIVE: [&str; 9] = [
    "configprops",
    "env",
    "heapdump",
    "httpexchanges",
    "logfile",
    "loggers",
    "sessions",
    "shutdown",
    "threaddump",
];

pub fn summarize(report: &Value) -> String {
    let mut sections = vec![chains(&report["chains"])];
    let shadowed = items(&report["shadowed"]);
    if !shadowed.is_empty() {
        sections.push(format!(
            "Shadowed chains:\n{}",
            shadowed
                .iter()
                .map(|entry| format!("  {}", shadowed_chain(entry)))
                .collect::<Vec<_>>()
                .join("\n")
        ));
    }
    let methods = items(&report["securedMethods"]);
    if !methods.is_empty() {
        sections.push(format!(
            "Secured methods:\n{}",
            methods
                .iter()
                .map(secured_method)
                .collect::<Vec<_>>()
                .join("\n")
        ));
    }
    if open_endpoints(report).next().is_some() {
        sections.push(open_section(report));
    }
    sections.join("\n\n")
}

/// The application's own endpoints one per line, the Actuator endpoints in a single one.
fn open_section(report: &Value) -> String {
    let (actuator, own): (Vec<&Value>, Vec<&Value>) = open_endpoints(report)
        .partition(|endpoint| text(&endpoint["handler"]).starts_with("Actuator "));
    let mut lines = vec![format!(
        "Endpoints an anonymous user can call, {} of {}:",
        actuator.len() + own.len(),
        items(&report["endpoints"]).len()
    )];
    lines.extend(own.iter().take(OPEN_ENDPOINTS).map(|endpoint| {
        format!(
            "  {} {} ({}) -> {}",
            text(&endpoint["method"]),
            text(&endpoint["pattern"]),
            text(&endpoint["access"]),
            text(&endpoint["handler"])
        )
    }));
    if own.len() > OPEN_ENDPOINTS {
        lines.push(format!("  ... and {} more", own.len() - OPEN_ENDPOINTS));
    }
    if !actuator.is_empty() {
        let mut paths: Vec<String> = actuator
            .iter()
            .map(|endpoint| {
                let path = text(&endpoint["pattern"]);
                match text(&endpoint["method"]) {
                    "GET" => path.to_owned(),
                    method => format!("{method} {path}"),
                }
            })
            .collect();
        paths.dedup();
        lines.push(format!("  Actuator: {}", paths.join(", ")));
    }
    lines.join("\n")
}

/// Endpoints as reported by spring-security-inspector 1.0 and later.
fn open_endpoints(report: &Value) -> impl Iterator<Item = &Value> {
    items(&report["endpoints"])
        .iter()
        .filter(|endpoint| endpoint["open"] == true)
}

pub fn simulation(result: &Value) -> String {
    let method = text(&result["method"]);
    let path = text(&result["path"]);
    let authorities = strings(&result["authorities"]);
    let user = if authorities.is_empty() {
        "an anonymous user".to_owned()
    } else {
        format!("a user with {}", authorities.join(", "))
    };
    let request = format!("{method} {path} by {user}");
    let chain = &result["chain"];
    if chain.is_null() {
        return format!("{request}: no filter chain matches, Spring Security does not handle it.");
    }
    let outcome = match result["granted"].as_bool() {
        Some(true) => "GRANTED".to_owned(),
        Some(false) => "DENIED".to_owned(),
        None => "no AuthorizationFilter in this chain, so access is not checked".to_owned(),
    };
    let mut lines = vec![
        format!("{request}: {outcome}"),
        format!("  handled by {}", chain_name(chain)),
    ];
    let rule = &result["rule"];
    if rule.is_null() {
        lines.extend(rules(chain));
    } else {
        lines.push(format!("  because of {}", self::rule(rule)));
    }
    if let Some(decision) = result["decision"].as_str() {
        lines.push(format!("  decision: {decision}"));
    }
    lines.join("\n")
}

fn chains(chains: &Value) -> String {
    let chains = items(chains);
    if chains.is_empty() {
        return "No security filter chains.".to_owned();
    }
    let described: Vec<String> = chains
        .iter()
        .map(|chain| {
            let mut lines = vec![format!(
                "{} ({} filters)",
                chain_name(chain),
                items(&chain["filters"]).len()
            )];
            lines.extend(rules(chain));
            lines.join("\n")
        })
        .collect();
    format!(
        "Filter chains in the order they are tried:\n{}",
        described.join("\n")
    )
}

fn chain_name(chain: &Value) -> String {
    let order = chain["order"].as_i64().unwrap_or_default();
    let matcher = text(&chain["requestMatcher"]);
    match chain["beanName"].as_str() {
        Some(bean) => format!("#{order} {bean} for {matcher}"),
        None => format!("#{order} for {matcher}"),
    }
}

fn rules(chain: &Value) -> Vec<String> {
    items(&chain["authorizationRules"])
        .iter()
        .map(|rule| format!("  {}", self::rule(rule)))
        .collect()
}

fn rule(rule: &Value) -> String {
    format!(
        "{} -> {}",
        text(&rule["requestMatcher"]),
        text(&rule["access"])
    )
}

fn shadowed_chain(entry: &Value) -> String {
    format!(
        "{} is never reached for {}: {} matches these requests first.",
        chain_name(&entry["chain"]),
        text(&entry["pattern"]),
        chain_name(&entry["shadowedBy"])
    )
}

fn secured_method(method: &Value) -> String {
    let name = format!("{}.{}", text(&method["beanName"]), text(&method["method"]));
    let ignored = strings(&method["ignoredAnnotations"]);
    strings(&method["annotations"])
        .into_iter()
        .map(|annotation| {
            if ignored.contains(&annotation) {
                format!("  {name}: {annotation} NOT CHECKED, this kind of method security is not enabled")
            } else {
                format!("  {name}: {annotation}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn items(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn strings(value: &Value) -> Vec<&str> {
    items(value).iter().filter_map(Value::as_str).collect()
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or("?")
}

/// Chains that are never reached, annotations that are not checked and sensitive Actuator endpoints without protection.
pub fn problems(report: &Value) -> Vec<String> {
    let ignored = items(&report["securedMethods"])
        .iter()
        .filter(|method| !items(&method["ignoredAnnotations"]).is_empty())
        .map(|method| {
            format!(
                "{} on {}.{} is not checked, this kind of method security is not enabled",
                strings(&method["ignoredAnnotations"]).join(", "),
                text(&method["beanName"]),
                text(&method["method"])
            )
        });
    let exposed: Vec<&str> = SENSITIVE
        .into_iter()
        .filter(|id| {
            let handler = format!("Actuator web endpoint '{id}'");
            open_endpoints(report).any(|endpoint| endpoint["handler"] == handler.as_str())
        })
        .collect();
    let exposed = (!exposed.is_empty()).then(|| {
        format!(
            "anonymous users can call the Actuator endpoints {}",
            exposed.join(", ")
        )
    });
    items(&report["shadowed"])
        .iter()
        .map(shadowed_chain)
        .chain(ignored)
        .chain(exposed)
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn api_chain() -> Value {
        json!({
            "order": 1,
            "beanName": "apiChain",
            "requestMatcher": "PathPattern [/api/**]",
            "filters": ["CsrfFilter", "AuthorizationFilter"],
            "authorizationRules": [
                { "requestMatcher": "PathPattern [GET /api/products]", "access": "permitAll" },
                { "requestMatcher": "any request", "access": "authenticated" }
            ]
        })
    }

    fn admin_chain() -> Value {
        json!({
            "order": 2,
            "beanName": "adminChain",
            "requestMatcher": "PathPattern [/api/admin/**]",
            "filters": ["AuthorizationFilter"],
            "authorizationRules": [{ "requestMatcher": "any request", "access": "hasRole('ADMIN')" }]
        })
    }

    #[test]
    fn summarizes_chains_shadowed_chains_and_secured_methods() {
        let report = json!({
            "chains": [api_chain(), admin_chain()],
            "shadowed": [{ "chain": admin_chain(), "pattern": "/api/admin/**", "shadowedBy": api_chain() }],
            "securedMethods": [{
                "beanName": "orderService",
                "method": "refund(Long)",
                "annotations": ["@PreAuthorize(\"isAuthenticated()\")", "@Secured({\"ROLE_SUPPORT\"})"],
                "ignoredAnnotations": ["@Secured({\"ROLE_SUPPORT\"})"]
            }]
        });
        assert_eq!(
            summarize(&report),
            "Filter chains in the order they are tried:\n\
             #1 apiChain for PathPattern [/api/**] (2 filters)\n  \
             PathPattern [GET /api/products] -> permitAll\n  \
             any request -> authenticated\n\
             #2 adminChain for PathPattern [/api/admin/**] (1 filters)\n  \
             any request -> hasRole('ADMIN')\n\n\
             Shadowed chains:\n  \
             #2 adminChain for PathPattern [/api/admin/**] is never reached for /api/admin/**: \
             #1 apiChain for PathPattern [/api/**] matches these requests first.\n\n\
             Secured methods:\n  \
             orderService.refund(Long): @PreAuthorize(\"isAuthenticated()\")\n  \
             orderService.refund(Long): @Secured({\"ROLE_SUPPORT\"}) NOT CHECKED, this kind of method security is not enabled"
        );
    }

    #[test]
    fn describes_a_granted_request() {
        let result = json!({
            "method": "DELETE",
            "path": "/api/admin/users",
            "authorities": ["ROLE_USER"],
            "chain": api_chain(),
            "granted": true,
            "decision": "AuthorizationDecision [granted=true]"
        });
        assert_eq!(
            simulation(&result),
            "DELETE /api/admin/users by a user with ROLE_USER: GRANTED\n  \
             handled by #1 apiChain for PathPattern [/api/**]\n  \
             PathPattern [GET /api/products] -> permitAll\n  \
             any request -> authenticated\n  \
             decision: AuthorizationDecision [granted=true]"
        );
    }

    #[test]
    fn describes_a_request_no_chain_handles() {
        let result =
            json!({ "method": "GET", "path": "/assets/app.css", "authorities": [], "chain": null });
        assert_eq!(
            simulation(&result),
            "GET /assets/app.css by an anonymous user: no filter chain matches, Spring Security does not handle it."
        );
    }

    #[test]
    fn describes_a_chain_without_authorization_filter() {
        let result = json!({
            "method": "GET",
            "path": "/assets/app.css",
            "authorities": [],
            "chain": { "order": 0, "beanName": null, "requestMatcher": "PathPattern [/assets/**]", "filters": [], "authorizationRules": [] },
            "granted": null,
            "decision": null
        });
        assert_eq!(
            simulation(&result),
            "GET /assets/app.css by an anonymous user: no AuthorizationFilter in this chain, so access is not checked\n  \
             handled by #0 for PathPattern [/assets/**]"
        );
    }

    #[test]
    fn finds_unreachable_chains_and_ignored_annotations() {
        let report = json!({
            "shadowed": [{
                "chain": { "order": 1, "beanName": "admin", "requestMatcher": "/api/admin/**" },
                "pattern": "/api/admin/**",
                "shadowedBy": { "order": 0, "beanName": "api", "requestMatcher": "/api/**" }
            }],
            "securedMethods": [
                { "beanName": "orders", "method": "cancel()", "annotations": ["@Secured"], "ignoredAnnotations": ["@Secured"] },
                { "beanName": "orders", "method": "list()", "annotations": ["@PreAuthorize"], "ignoredAnnotations": [] }
            ]
        });
        assert_eq!(
            problems(&report),
            [
                "#1 admin for /api/admin/** is never reached for /api/admin/**: #0 api for /api/** matches these requests first.",
                "@Secured on orders.cancel() is not checked, this kind of method security is not enabled"
            ]
        );
    }

    #[test]
    fn lists_open_endpoints() {
        let endpoint = |pattern: &str, handler: &str, open: bool| json!({ "method": "GET", "pattern": pattern, "handler": handler, "access": "permitAll", "open": open });
        let report = json!({ "chains": [], "endpoints": [
            endpoint("/actuator/env", "Actuator web endpoint 'env'", true),
            endpoint("/actuator/health", "Actuator web endpoint 'health'", true),
            endpoint("/orders", "Orders#list()", false)
        ] });
        assert!(summarize(&report).ends_with(
            "Endpoints an anonymous user can call, 2 of 3:\n  \
             Actuator: /actuator/env, /actuator/health"
        ));
        assert_eq!(
            problems(&report),
            ["anonymous users can call the Actuator endpoints env"]
        );
    }

    #[test]
    fn names_the_rule_that_decides() {
        let result = json!({
            "method": "GET", "path": "/orders", "authorities": [], "granted": false,
            "chain": { "order": 0, "requestMatcher": "any request", "authorizationRules": [{}, {}] },
            "rule": { "requestMatcher": "PathPattern [/orders/**]", "access": "authenticated" }
        });
        assert_eq!(
            simulation(&result),
            "GET /orders by an anonymous user: DENIED\n  \
             handled by #0 for any request\n  \
             because of PathPattern [/orders/**] -> authenticated"
        );
    }
}
