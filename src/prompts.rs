use rmcp::{
    handler::server::wrapper::Parameters,
    model::{PromptMessage, Role},
    prompt, prompt_router,
};
use schemars::JsonSchema;
use serde::Deserialize;

use crate::server::Sprig;

/// Clients pass the arguments in alphabetical order, so the names make "POST /api/orders" work.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct FailingRequest {
    /// HTTP method of the request that fails, e.g. "POST".
    method: String,
    /// Path of the request that fails, e.g. "/api/orders".
    path: String,
    /// What goes wrong, e.g. "403 for a user with ROLE_USER".
    problem: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct Problem {
    /// What you noticed, e.g. "slow since this morning".
    problem: Option<String>,
}

#[prompt_router(vis = "pub")]
impl Sprig {
    #[prompt(description = "Find out what is wrong with the running application")]
    async fn troubleshoot(&self, Parameters(request): Parameters<Problem>) -> Vec<PromptMessage> {
        user(format!(
            "Find out what is wrong with the running Spring Boot application.{}\n\n\
             1. Call `diagnose` for an overview.\n\
             2. Follow up on every problem it reports with the matching tool, e.g. `exceptions` for logged errors, `http_exchanges` for failing requests, `slow_endpoints` and `profile` if it is slow or `thread_dump` for blocked threads.\n\
             3. Read the code that causes the problem.\n\n\
             Report the cause with the evidence you found and suggest a fix. Say so if the tools do not show a cause.",
            noticed(request.problem)
        ))
    }

    #[prompt(description = "Find out why a request fails")]
    async fn failing_request(
        &self,
        Parameters(request): Parameters<FailingRequest>,
    ) -> Vec<PromptMessage> {
        user(format!(
            "Find out why the request {} {} to the running Spring Boot application fails.{}\n\n\
             1. Call `explain_request` with its path, method and the roles of the user. It shows the controller method, the security decision and earlier results.\n\
             2. If access is denied, compare the security chain with the configuration in the code, and look for failed logins with `audit_events` if it is available. If the handler fails, look for the exception with `exceptions`.\n\
             3. Check the configuration the handler depends on with `config` and `beans`.\n\n\
             Report the cause and suggest a fix.",
            request.method,
            request.path,
            noticed(request.problem)
        ))
    }

    #[prompt(description = "Find out why the application is slow")]
    async fn slow_application(
        &self,
        Parameters(request): Parameters<Problem>,
    ) -> Vec<PromptMessage> {
        user(format!(
            "Find out why the running Spring Boot application is slow.{}\n\n\
             1. Call `slow_endpoints` for the requests that take the most time and `diagnose` for full connection pools, blocked threads and memory.\n\
             2. Call `profile` while the slow requests run. Code that computes shows up there. If it shows little, the threads wait: call `thread_dump` to see for what, usually a database, another service or a lock.\n\
             3. Read the code of the slowest endpoint. Look for queries in a loop, calls to other services one after the other and missing caches.\n\n\
             Report where the time goes with the numbers you measured and suggest the change that helps most. Say so if the measurements do not show a cause.",
            noticed(request.problem)
        ))
    }

    #[prompt(description = "Look for a memory leak, needs --allow-heap-dump")]
    async fn memory_leak(&self) -> Vec<PromptMessage> {
        user(
            "Check whether the running Spring Boot application has a memory leak.\n\n\
             1. Call `metrics` for jvm.memory.used with the tag area:heap and for jvm.gc.pause.\n\
             2. Call `heap_histogram`, let the application work for a while, then call it again. It lists the classes that grew. The application pauses meanwhile, so ask first if it is a production system.\n\
             3. For application classes that keep growing, find the field that holds them in the code, usually a static or singleton collection or a cache without a limit.\n\n\
             Report which class grows, what holds it and how to fix it. Growth between two calls can also be normal caching, so say how sure you are."
                .to_owned(),
        )
    }

    #[prompt(description = "Review the Spring Security setup of the running application")]
    async fn security_review(&self) -> Vec<PromptMessage> {
        user(
            "Review the Spring Security setup of the running application.\n\n\
             1. Call `security` for the filter chains, chains that are never reached, rules that never apply, annotations that are not checked, sessions without CSRF protection or shared with every website, endpoints without a chain, weak password encoders, hidden errors and the endpoints an anonymous user can call.\n\
             2. If it does not list open endpoints, call `mappings` and use `simulate_request` without roles for every endpoint that reads or changes data. Use it with a normal role for admin endpoints in any case.\n\
             3. Call `vulnerabilities` if it is available.\n\n\
             List endpoints that are open or too open, the most critical first, with the rule that causes it and the change you suggest."
                .to_owned(),
        )
    }
}

fn user(text: String) -> Vec<PromptMessage> {
    vec![PromptMessage::new_text(Role::User, text)]
}

fn noticed(problem: Option<String>) -> String {
    problem
        .filter(|problem| !problem.trim().is_empty())
        .map(|problem| format!(" What was noticed: {}.", problem.trim_end_matches('.')))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mentions_the_noticed_problem_if_there_is_one() {
        assert_eq!(
            noticed(Some("slow since today.".to_owned())),
            " What was noticed: slow since today."
        );
        assert_eq!(noticed(Some(" ".to_owned())), "");
        assert_eq!(noticed(None), "");
    }

    #[test]
    fn offers_the_prompts() {
        let mut names: Vec<String> = Sprig::prompt_router()
            .list_all()
            .into_iter()
            .map(|prompt| prompt.name)
            .collect();
        names.sort();
        assert_eq!(
            names,
            [
                "failing_request",
                "memory_leak",
                "security_review",
                "slow_application",
                "troubleshoot"
            ]
        );
    }
}
