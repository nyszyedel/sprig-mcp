use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

const DIFFERENCES: usize = 50;
const OPEN_ENDPOINTS: usize = 40;
/// Actuator endpoints that reveal secrets or change the application.
const SENSITIVE: [&str; 10] = [
    "auditevents",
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

/// The field of the report, its title and the text for each entry.
type Finding = (&'static str, &'static str, fn(&Value) -> String);

const FINDINGS: [Finding; 13] = [
    ("shadowed", "Shadowed chains", shadowed_chain),
    ("shadowedRules", "Rules that never apply", shadowed_rule),
    (
        "missingCsrfProtection",
        "Sessions without CSRF protection",
        unprotected_session,
    ),
    (
        "unsafeCors",
        "Sessions shared with every website",
        unsafe_cors,
    ),
    (
        "missingFrameOptions",
        "Pages that every website can frame",
        framed_pages,
    ),
    (
        "sessionFixations",
        "Sessions that keep their id after the login",
        session_fixation,
    ),
    (
        "unhandledEndpoints",
        "Endpoints without a chain",
        unhandled_endpoint,
    ),
    (
        "openWriteEndpoints",
        "Endpoints that change data without a login",
        open_write,
    ),
    ("openH2Consoles", "Open H2 console", open_h2_console),
    (
        "weakPasswordEncoders",
        "Weak password encoders",
        weak_encoder,
    ),
    (
        "uncheckedAudiences",
        "Tokens for other applications",
        unchecked_audience,
    ),
    (
        "mixedRolePrefixes",
        "Roles with and without the prefix ROLE_",
        mixed_role,
    ),
    (
        "repeatedFilters",
        "Filters that run too often",
        repeated_filter,
    ),
];

pub fn summarize(report: &Value) -> String {
    let mut sections = vec![chains(&report["chains"])];
    for (key, title, describe) in FINDINGS {
        let lines: Vec<String> = items(&report[key])
            .iter()
            .map(|entry| format!("  {}", describe(entry)))
            .collect();
        if !lines.is_empty() {
            sections.push(format!("{title}:\n{}", lines.join("\n")));
        }
    }
    if let Some(hidden) = hidden_errors(report) {
        sections.push(format!("Hidden errors:\n  {hidden}"));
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

/// What an endpoint requires.
#[derive(Default, PartialEq)]
struct Access {
    rules: BTreeSet<String>,
    open: bool,
}

pub fn compare(left: (&str, &Value), right: (&str, &Value)) -> Result<String, String> {
    let (left_access, right_access) = (access(left)?, access(right)?);
    let endpoints: BTreeSet<_> = left_access.keys().chain(right_access.keys()).collect();
    let mut only_open_left = Vec::new();
    let mut only_open_right = Vec::new();
    let mut different = Vec::new();
    let mut only_left = Vec::new();
    let mut only_right = Vec::new();
    for endpoint in &endpoints {
        let (pattern, method) = endpoint;
        let name = format!("  {method} {pattern}");
        match (left_access.get(*endpoint), right_access.get(*endpoint)) {
            (Some(one), Some(other)) if one != other => {
                let (one_rule, other_rule) = (one.describe(), other.describe());
                match (one.open, other.open) {
                    (true, false) => only_open_left
                        .push(format!("{name}: {one_rule}, in {} {other_rule}", right.0)),
                    (false, true) => only_open_right
                        .push(format!("{name}: {other_rule}, in {} {one_rule}", left.0)),
                    _ => different.push(format!("{name}: {one_rule} | {other_rule}")),
                }
            }
            (Some(access), None) => only_left.push(format!("{name}: {}", access.describe())),
            (None, Some(access)) => only_right.push(format!("{name}: {}", access.describe())),
            _ => {}
        }
    }
    let sections: Vec<String> = [
        (
            format!("Open in {} but not in {}:", left.0, right.0),
            only_open_left,
        ),
        (
            format!("Open in {} but not in {}:", right.0, left.0),
            only_open_right,
        ),
        (
            format!("Different rules, {} | {}:", left.0, right.0),
            different,
        ),
        (format!("Only in {}:", left.0), only_left),
        (format!("Only in {}:", right.0), only_right),
    ]
    .into_iter()
    .filter(|(_, lines)| !lines.is_empty())
    .map(|(title, mut lines)| {
        let more = lines.len().saturating_sub(DIFFERENCES);
        lines.truncate(DIFFERENCES);
        if more > 0 {
            lines.push(format!("  ... and {more} more"));
        }
        format!("{title}\n{}", lines.join("\n"))
    })
    .collect();
    if sections.is_empty() {
        return Ok(format!(
            "{} and {} have the same rules for all {} endpoints.",
            left.0,
            right.0,
            endpoints.len()
        ));
    }
    Ok(sections.join("\n\n"))
}

impl Access {
    fn describe(&self) -> String {
        let rules = Vec::from_iter(self.rules.iter().map(String::as_str)).join(" or ");
        if self.open {
            format!("{rules} (open)")
        } else {
            rules
        }
    }
}

/// Access by pattern and method. Handlers that share both, e.g. for different media types, are taken together.
fn access((name, report): (&str, &Value)) -> Result<BTreeMap<(String, String), Access>, String> {
    let endpoints = report["endpoints"].as_array().ok_or_else(|| {
        format!("{name} does not list its endpoints, it needs spring-security-inspector 1.0.")
    })?;
    let mut access: BTreeMap<_, Access> = BTreeMap::new();
    for endpoint in endpoints {
        let key = (
            text(&endpoint["pattern"]).to_owned(),
            text(&endpoint["method"]).to_owned(),
        );
        let mut rule = vec![text(&endpoint["access"])];
        rule.extend(strings(&endpoint["annotations"]));
        let entry = access.entry(key).or_default();
        entry.rules.insert(rule.join(" and "));
        entry.open |= endpoint["open"] == true;
    }
    Ok(access)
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

/// Whether CORS blocks the simulated request, as an additional line. Empty if no origin was given.
pub fn cors(result: &Value, origin: &str) -> String {
    if origin.is_empty() {
        return String::new();
    }
    let cors = &result["cors"];
    if cors.is_null() {
        return "\n  CORS: not checked, this needs spring-security-inspector 1.0".to_owned();
    }
    let outcome = match cors["allowed"].as_bool() {
        Some(true) => "ALLOWED",
        Some(false) => "BLOCKED",
        None => "unknown",
    };
    format!(
        "\n  CORS for {origin}: {outcome}. {}",
        text(&cors["explanation"])
    )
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

/// Reported by spring-security-inspector 1.0 and later.
fn hidden_errors(report: &Value) -> Option<String> {
    let hidden = report["hiddenErrors"].as_object()?;
    let chain = hidden["chain"]
        .as_str()
        .map_or_else(|| format!("chain #{}", hidden["order"]), str::to_owned);
    Some(format!(
        "{chain} denies the error page {} to anonymous users. If {} fails, they get a 401, a 403 or the login page instead of the 400, 404 or 500. Fix: dispatcherTypeMatchers(DispatcherType.ERROR).permitAll() as the first rule.",
        text(&hidden["path"]),
        text(&hidden["example"])
    ))
}

/// Reported by spring-security-inspector 1.0 and later.
fn unhandled_endpoint(entry: &Value) -> String {
    format!(
        "No chain handles {}, everybody can call it. Fix: a last chain without securityMatcher that ends in anyRequest().authenticated()",
        text(&entry["endpoint"])
    )
}

/// `hasRole("ADMIN")` needs `ROLE_ADMIN`, `hasAuthority("ADMIN")` does not.
fn mixed_role(entry: &Value) -> String {
    let role = text(&entry["role"]);
    let places = |key: &str| {
        let all: Vec<&str> = items(&entry[key]).iter().map(text).collect();
        let shown = all[..all.len().min(3)].join(", ");
        if all.len() > 3 {
            format!("{shown} and {} more", all.len() - 3)
        } else {
            shown
        }
    };
    format!(
        "A user who passes one check for {role} fails the other. ROLE_{role} is needed by {}. {role} is needed by {}. Fix: hasRole everywhere if the users have ROLE_{role}, else hasAuthority",
        places("withPrefix"),
        places("withoutPrefix")
    )
}

/// Spring runs filter beans for every request, not only in the chain they are added to.
fn repeated_filter(entry: &Value) -> String {
    let chains = |key: &str| {
        let names: Vec<&str> = items(&entry[key]).iter().map(text).collect();
        names.join(", ")
    };
    let own = chains("chains");
    let mut effects = Vec::new();
    if entry["twice"] == true {
        effects.push(format!("twice for the requests of chain {own}"));
    }
    if !items(&entry["otherChains"]).is_empty() {
        effects.push(format!(
            "for the requests of chain {}",
            chains("otherChains")
        ));
    }
    format!(
        "Filter {} is part of chain {own}, but as a bean it also runs {}. Fix: create it where the chain is built, or add a FilterRegistrationBean with setEnabled(false)",
        text(&entry["beanName"]),
        effects.join(" and ")
    )
}

fn weak_encoder(entry: &Value) -> String {
    format!(
        "PasswordEncoder {} does not protect new passwords, {} {}. Fix: PasswordEncoderFactories.createDelegatingPasswordEncoder()",
        text(&entry["beanName"]),
        text(&entry["encoder"]),
        text(&entry["reason"])
    )
}

fn chain_of(entry: &Value) -> String {
    entry["chain"]
        .as_str()
        .map_or_else(|| format!("chain #{}", entry["order"]), str::to_owned)
}

fn unsafe_cors(entry: &Value) -> String {
    format!(
        "{} accepts the session of a logged-in user and CORS allows every origin together with credentials, e.g. for {}, so any website may read the user's data. Fix: list the trusted origins or remove allowCredentials",
        chain_of(entry),
        text(&entry["endpoint"])
    )
}

fn open_write(entry: &Value) -> String {
    let rule = &entry["rule"];
    let reason = if rule.is_null() {
        "its chain has no authorizeHttpRequests".to_owned()
    } else {
        format!(
            "of {} for {}",
            text(&rule["access"]),
            text(&rule["requestMatcher"])
        )
    };
    format!(
        "Everybody can call {} without a login because {reason}. Fix: open only what has to be open, e.g. requestMatchers(HttpMethod.GET, ...).permitAll(), or name the method in the rule if it is on purpose",
        text(&entry["endpoint"])
    )
}

fn open_h2_console(entry: &Value) -> String {
    format!(
        "Everybody can open the H2 console at {}. Whoever knows the database login can run any SQL there, and with it code on the server. Fix: spring.h2.console.enabled=false outside of development",
        text(&entry["path"])
    )
}

fn unchecked_audience(entry: &Value) -> String {
    format!(
        "{} accepts tokens that the authorization server issued for other applications, so whoever runs one of them can use the tokens of its users here. Fix: {}",
        text(&entry["beanName"]),
        text(&entry["fix"])
    )
}

fn session_fixation(entry: &Value) -> String {
    format!(
        "{} for {} keeps the session id when a user logs in, so an attacker who planted the id before is logged in, too. Fix: remove sessionFixation().none()",
        chain_of(entry),
        text(&entry["chainMatcher"])
    )
}

fn framed_pages(entry: &Value) -> String {
    format!(
        "{} for {} accepts the session of a logged-in user but lets every website show its pages in a frame, so an attacker can trick users into clicking on them. Fix: frameOptions.sameOrigin() instead of disable()",
        chain_of(entry),
        text(&entry["chainMatcher"])
    )
}

fn unprotected_session(entry: &Value) -> String {
    format!(
        "{} for {} accepts the session of a logged-in user without checking CSRF tokens, so other websites can send requests in the user's name.",
        chain_of(entry),
        text(&entry["chainMatcher"])
    )
}

fn shadowed_rule(entry: &Value) -> String {
    let chain = chain_of(entry);
    let reason = if entry["shadowedBy"].is_null() {
        format!("the chain only handles {}", text(&entry["chainMatcher"]))
    } else {
        format!(
            "{} comes first and matches these requests",
            rule(&entry["shadowedBy"])
        )
    };
    format!(
        "{} for {} in {chain} never applies: {reason}.",
        text(&entry["rule"]["access"]),
        text(&entry["pattern"])
    )
}

fn secured_method(method: &Value) -> String {
    let name = format!("{}.{}", text(&method["beanName"]), text(&method["method"]));
    let ignored = strings(&method["ignoredAnnotations"]);
    strings(&method["annotations"])
        .into_iter()
        .map(|annotation| {
            if ignored.contains(&annotation) {
                format!(
                    "  {name}: {annotation} NOT CHECKED, {}",
                    why_ignored(method)
                )
            } else {
                format!("  {name}: {annotation}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn why_ignored(method: &Value) -> String {
    match method["obstacle"].as_str() {
        Some(obstacle) => format!("the proxy never sees calls of a {obstacle} method"),
        None => "this kind of method security is not enabled".into(),
    }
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
                "{} on {}.{} is not checked, {}",
                strings(&method["ignoredAnnotations"]).join(", "),
                text(&method["beanName"]),
                text(&method["method"]),
                why_ignored(method)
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
    FINDINGS
        .iter()
        .flat_map(|(key, _, describe)| items(&report[*key]).iter().map(describe))
        .chain(hidden_errors(report))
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
                { "beanName": "orders", "method": "list()", "annotations": ["@PreAuthorize"], "ignoredAnnotations": [] },
                {
                    "beanName": "orders", "method": "refund()", "annotations": ["@PreAuthorize"],
                    "ignoredAnnotations": ["@PreAuthorize"], "obstacle": "private"
                }
            ]
        });
        assert_eq!(
            problems(&report),
            [
                "#1 admin for /api/admin/** is never reached for /api/admin/**: #0 api for /api/** matches these requests first.",
                "@Secured on orders.cancel() is not checked, this kind of method security is not enabled",
                "@PreAuthorize on orders.refund() is not checked, the proxy never sees calls of a private method"
            ]
        );
    }

    #[test]
    fn finds_rules_that_never_apply() {
        let report = json!({ "chains": [], "shadowedRules": [{
            "chain": "api", "order": 0, "pattern": "/api/admin/**",
            "rule": { "requestMatcher": "PathPattern [/api/admin/**]", "access": "hasRole('ADMIN')" },
            "shadowedBy": { "requestMatcher": "PathPattern [/api/**]", "access": "authenticated" }
        }] });
        let expected = "hasRole('ADMIN') for /api/admin/** in api never applies: PathPattern [/api/**] -> authenticated comes first and matches these requests.";
        assert_eq!(problems(&report), [expected]);
        assert!(summarize(&report).ends_with(&format!("Rules that never apply:\n  {expected}")));

        let outside = json!({ "shadowedRules": [{
            "chain": null, "order": 2, "chainMatcher": "PathPattern [/api/**]", "pattern": "/admin/**",
            "rule": { "access": "denyAll" }, "shadowedBy": null
        }] });
        assert_eq!(
            problems(&outside),
            [
                "denyAll for /admin/** in chain #2 never applies: the chain only handles PathPattern [/api/**]."
            ]
        );
    }

    #[test]
    fn finds_sessions_without_csrf_protection() {
        let report = json!({ "chains": [], "missingCsrfProtection": [
            { "chain": "api", "order": 0, "chainMatcher": "PathPattern [/api/**]" }
        ] });
        let expected = "api for PathPattern [/api/**] accepts the session of a logged-in user without checking CSRF tokens, so other websites can send requests in the user's name.";
        assert_eq!(problems(&report), [expected]);
        assert!(
            summarize(&report)
                .ends_with(&format!("Sessions without CSRF protection:\n  {expected}"))
        );
    }

    #[test]
    fn finds_sessions_shared_with_every_website() {
        let report = json!({ "chains": [], "unsafeCors": [
            { "chain": "webChain", "order": 1, "endpoint": "GET /account" },
            { "chain": null, "order": 2, "endpoint": "GET /orders" }
        ] });
        let problems = problems(&report);
        assert!(problems[0].starts_with("webChain accepts the session of a logged-in user and CORS allows every origin together with credentials, e.g. for GET /account"));
        assert!(problems[1].starts_with("chain #2 accepts"));
        assert!(summarize(&report).contains("Sessions shared with every website:\n  webChain"));
    }

    #[test]
    fn finds_changes_without_a_login() {
        let report = json!({ "chains": [], "openWriteEndpoints": [
            { "endpoint": "DELETE /api/products/{id}", "handler": "ProductController#delete()",
              "rule": { "requestMatcher": "PathPattern [/api/**]", "access": "permitAll" } },
            { "endpoint": "PUT /plain", "handler": "PlainController#put()", "rule": null }
        ] });
        let problems = problems(&report);
        assert!(problems[0].starts_with("Everybody can call DELETE /api/products/{id} without a login because of permitAll for PathPattern [/api/**]. Fix:"));
        assert!(problems[1].contains(
            "PUT /plain without a login because its chain has no authorizeHttpRequests."
        ));
        assert!(
            summarize(&report).contains("Endpoints that change data without a login:\n  Everybody")
        );
    }

    #[test]
    fn finds_pages_that_every_website_can_frame() {
        let report = json!({ "chains": [], "missingFrameOptions": [
            { "chain": "webChain", "order": 1, "chainMatcher": "any request" }
        ] });
        let problems = problems(&report);
        assert!(problems[0].starts_with(
            "webChain for any request accepts the session of a logged-in user but lets every website"
        ));
        assert!(summarize(&report).ends_with(&format!(
            "Pages that every website can frame:\n  {}",
            problems[0]
        )));
    }

    #[test]
    fn finds_sessions_that_keep_their_id() {
        let report = json!({ "chains": [], "sessionFixations": [
            { "chain": "webChain", "order": 1, "chainMatcher": "any request" }
        ] });
        let problems = problems(&report);
        assert!(problems[0].starts_with("webChain for any request keeps the session id"));
    }

    #[test]
    fn reports_endpoints_without_a_chain() {
        let report = json!({ "chains": [], "unhandledEndpoints": [
            { "endpoint": "GET /reports", "handler": "ReportController#list()" }
        ] });
        let expected = "No chain handles GET /reports, everybody can call it. Fix: a last chain without securityMatcher that ends in anyRequest().authenticated()";
        assert_eq!(problems(&report), [expected]);
        assert!(summarize(&report).ends_with(&format!("Endpoints without a chain:\n  {expected}")));
    }

    #[test]
    fn finds_weak_password_encoders() {
        let report = json!({ "chains": [], "weakPasswordEncoders": [
            { "beanName": "encoder", "encoder": "NoOpPasswordEncoder", "reason": "stores them as plain text" }
        ] });
        let expected = "PasswordEncoder encoder does not protect new passwords, NoOpPasswordEncoder stores them as plain text. Fix: PasswordEncoderFactories.createDelegatingPasswordEncoder()";
        assert_eq!(problems(&report), [expected]);
        assert!(summarize(&report).ends_with(&format!("Weak password encoders:\n  {expected}")));
    }

    #[test]
    fn finds_an_open_h2_console() {
        let report = json!({ "chains": [], "openH2Consoles": [{ "path": "/h2-console/*" }] });
        assert!(
            problems(&report)[0].starts_with("Everybody can open the H2 console at /h2-console/*.")
        );
        assert!(summarize(&report).contains("Open H2 console:\n  Everybody"));
    }

    #[test]
    fn finds_tokens_for_other_applications() {
        let report = json!({ "chains": [], "uncheckedAudiences": [{ "beanName": "jwtDecoderByIssuerUri", "fix": "Set the audience." }] });
        let problems = problems(&report);
        assert!(problems[0].starts_with("jwtDecoderByIssuerUri accepts tokens"));
        assert!(problems[0].ends_with("Fix: Set the audience."));
        assert!(
            summarize(&report).contains("Tokens for other applications:\n  jwtDecoderByIssuerUri")
        );
    }

    #[test]
    fn finds_roles_with_and_without_prefix() {
        let report = json!({ "chains": [], "mixedRolePrefixes": [{
            "role": "ADMIN",
            "withPrefix": ["hasRole('ADMIN') for PathPattern [/admin/**] in chain 'web'"],
            "withoutPrefix": ["@Secured({\"ADMIN\"}) at orders.delete()", "a", "b", "c", "d"]
        }] });
        let expected = "A user who passes one check for ADMIN fails the other. ROLE_ADMIN is needed by hasRole('ADMIN') for PathPattern [/admin/**] in chain 'web'. ADMIN is needed by @Secured({\"ADMIN\"}) at orders.delete(), a, b and 2 more. Fix: hasRole everywhere if the users have ROLE_ADMIN, else hasAuthority";
        assert_eq!(problems(&report), [expected]);
        assert!(summarize(&report).contains(expected));
    }

    #[test]
    fn finds_hidden_errors() {
        let report = json!({ "chains": [], "hiddenErrors": {
            "path": "/error", "chain": "api", "order": 0, "rule": null, "example": "POST /login"
        } });
        let expected = "api denies the error page /error to anonymous users. If POST /login fails, they get a 401, a 403 or the login page instead of the 400, 404 or 500. Fix: dispatcherTypeMatchers(DispatcherType.ERROR).permitAll() as the first rule.";
        assert_eq!(problems(&report), [expected]);
        assert!(summarize(&report).ends_with(&format!("Hidden errors:\n  {expected}")));
        assert!(problems(&json!({ "hiddenErrors": null })).is_empty());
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
    fn compares_the_access_rules_of_two_applications() {
        let endpoint = |method: &str, pattern: &str, access: &str, open: bool| json!({ "method": method, "pattern": pattern, "access": access, "annotations": [], "open": open });
        let staging = json!({ "endpoints": [
            endpoint("GET", "/orders", "permitAll", true),
            endpoint("DELETE", "/orders", "hasRole('ADMIN')", false),
            endpoint("GET", "/debug", "permitAll", true),
            endpoint("GET", "/home", "permitAll", true)
        ] });
        let mut production = json!({ "endpoints": [
            endpoint("GET", "/orders", "authenticated", false),
            endpoint("DELETE", "/orders", "authenticated", false),
            endpoint("GET", "/home", "permitAll", true)
        ] });
        production["endpoints"][0]["annotations"] = json!(["@Secured(\"ROLE_A\")"]);
        assert_eq!(
            compare(("staging", &staging), ("production", &production)).unwrap(),
            "Open in staging but not in production:\n  \
             GET /orders: permitAll (open), in production authenticated and @Secured(\"ROLE_A\")\n\n\
             Different rules, staging | production:\n  \
             DELETE /orders: hasRole('ADMIN') | authenticated\n\n\
             Only in staging:\n  \
             GET /debug: permitAll (open)"
        );
        assert!(
            compare(("production", &production), ("staging", &staging))
                .unwrap()
                .starts_with(
                    "Open in staging but not in production:\n  GET /orders: permitAll (open), in production authenticated"
                )
        );
        assert_eq!(
            compare(("a", &staging), ("b", &staging)).unwrap(),
            "a and b have the same rules for all 4 endpoints."
        );
        assert_eq!(
            compare(("a", &staging), ("old", &json!({ "chains": [] }))).unwrap_err(),
            "old does not list its endpoints, it needs spring-security-inspector 1.0."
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

    #[test]
    fn tells_whether_cors_blocks_the_request() {
        let blocked =
            json!({ "cors": { "allowed": false, "explanation": "The origin is not allowed." } });
        assert_eq!(
            cors(&blocked, "https://shop.example.com"),
            "\n  CORS for https://shop.example.com: BLOCKED. The origin is not allowed."
        );
        assert_eq!(cors(&blocked, ""), "");
        assert!(cors(&json!({}), "https://shop.example.com").contains("not checked"));
    }

    #[test]
    fn finds_filters_that_run_too_often() {
        let report = json!({ "chains": [], "repeatedFilters": [
            { "beanName": "tokenFilter", "chains": ["'api'"], "otherChains": ["'web'"], "twice": false },
            { "beanName": "logFilter", "chains": ["'api'", "'web'"], "otherChains": [], "twice": true }
        ] });
        let problems = problems(&report);
        assert!(problems[0].starts_with(
            "Filter tokenFilter is part of chain 'api', but as a bean it also runs for the requests of chain 'web'. Fix:"
        ));
        assert!(problems[1].contains("also runs twice for the requests of chain 'api', 'web'."));
    }
}
