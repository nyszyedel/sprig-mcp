# Changelog

## Unreleased

- `thread_pools` tool: busy threads of Tomcat or Jetty and of each executor, tasks that wait and why a pool does not grow
- `slow_endpoints` takes `seconds` and then counts only the requests of that time, e.g. after a deployment
- `diagnose` reports scheduled tasks that cannot start because another one occupies the only thread, `scheduled_tasks` marks them
- `security` and `diagnose` report JWT decoders that accept tokens for other applications and an open H2 console, needs the next version of spring-security-inspector

## 2.0.0

- **Changed:** sprig-mcp offers only tools whose endpoints the running application exposes, which leaves more of the agent's context for your code. `--all-tools` offers all of them as before
- `security` and `diagnose` report sessions that keep their id when a user logs in, needs spring-security-inspector 1.0

## 1.0.0

- `refresh_config` tool, only with `--allow-writes`: an application with Spring Cloud reads its configuration again
- `integration_flows` tool for Spring Integration: endpoints with their channels and failed messages, which `diagnose` reports too
- `sessions` tool for Spring Session: when the sessions of a user started, were last used and end, without their ids
- `modules` tool for Spring Modulith: which modules use each other through beans, types or events
- `changes` tool: what is different in the application since the agent looked at it first, e.g. after a restart with new code
- `--snapshot` saves the state of an application, `--changes-since` prints what is different later: version, endpoints, security rules, configuration and libraries
- `compare_mappings` tool: endpoints that only one of two applications has
- `kafka_consumers` tool: how many records the consumers are behind and when they catch up. `diagnose` reports topics nobody reads any more
- `memory` tool: heap, memory outside the heap and pauses of the garbage collector
- `connection_pools` tool for HikariCP: connections in use, waiting threads, timeouts and how long connections are held
- `--ignore` leaves known problems out of `--diagnose`, so a pipeline only fails because of new ones
- `--format json` prints a diagnosis for scripts, `--format github` as annotations of a workflow run

## 0.8.0

- `circuit_breakers` tool for Resilience4j: which circuit breaker rejects calls, since when and because of which error. `diagnose` reports open ones, also if `health` says UP
- GitHub Action that diagnoses an application after a deployment
- Listed in the MCP Registry as `io.github.nyszyedel/sprig-mcp`
- `metrics`, `slow_endpoints` and `diagnose` work with applications that expose `prometheus`, but not `metrics`
- `--wait` gives an application time to start before `--diagnose` checks it
- `gateway_routes` tool for Spring Cloud Gateway: which route takes a request, where it goes and which routes are never used
- `explain_request` names the route of a Spring Cloud Gateway instead of a 404, `diagnose` reports routes that are never used
- `diagnose` reports certificates of SSL bundles that have expired or will within two weeks
- `diagnose` reports settings that lose or leak data on a server, like `spring.jpa.hibernate.ddl-auto=create` with a real database, if the `env` endpoint shows values
- `health` and `info` show certificates in a readable form
- `security` and `diagnose` report endpoints that no security chain handles, needs spring-security-inspector 1.0
- `security` and `diagnose` report roles that are checked with `ROLE_` in one place and without it in another, needs spring-security-inspector 1.0
- `security` and `diagnose` report filters that run twice or for other chains because they are beans, needs spring-security-inspector 1.0
- `security` and `diagnose` report `PUT`, `PATCH` and `DELETE` endpoints that a wide rule opens to everybody, needs spring-security-inspector 1.0
- `security` and `diagnose` report chains whose pages every website can show in a frame, needs spring-security-inspector 1.0
- `security` and `diagnose` report password encoders that do not protect passwords, needs spring-security-inspector 1.0
- `security` and `diagnose` report `@PreAuthorize` on private, final and static methods, where it is never checked, needs spring-security-inspector 1.0

## 0.7.0

- `audit_events` tool for failed logins and denied access
- `exceptions` tool that counts the exceptions in the log by root cause and place in the code, those since the last start of the application first, with the methods that led to them
- `--diagnose` prints the problems of the applications and fails if there are any, for scripts and pipelines
- `diagnose` reports timeouts of the database connection pool and too many open files
- `diagnose` reports when all request threads are busy, async tasks pile up or garbage collection takes much CPU time
- `explain_request` tells when the client gets a 401 or 403 instead of the real error, needs spring-security-inspector 1.0
- `security` and `diagnose` report when a denied error page turns every 404 and 500 into a 401 or 403, needs spring-security-inspector 1.0
- `security` and `diagnose` report chains that share sessions with every website through CORS, needs spring-security-inspector 1.0
- `security` and `diagnose` report chains that use sessions without CSRF protection, needs spring-security-inspector 1.0
- Prompt `slow_application`
- `caches` shows the hit rate of caches that record statistics
- `diagnose` names the most frequent exceptions if the log file is exposed
- `explain_request` shows the exceptions of the controller method if the log file is exposed
- `simulate_request` and `explain_request` take the origin of a web page and tell whether CORS blocks its request and why, needs spring-security-inspector 1.0
- `explain_request` knows whether the chain ignores a path for CSRF, needs spring-security-inspector 1.0

## 0.6.0

- `config` shows the environment variable that overrides a property, before it reported the overridden value
- `mappings` works in WebFlux applications and shows the method of functional endpoints
- `config` takes a list from the first property source that sets one, like Spring Boot does
- `config` shows the default of a property that is not set, needs the `configprops` endpoint
- `diagnose` tool that looks for problems in all endpoints at once
- `explain_request` tool that follows a request from the controller mapping through Spring Security
- `heap_histogram` tool for memory leaks, only available with `--allow-heap-dump`
- `vulnerabilities` tool for known CVEs from osv.dev, only available with `--osv`
- `slow_endpoints` tool for the duration and errors of every endpoint, or of the requests to other services
- `profile` tool that samples thread dumps to show which methods use the CPU or wait
- `quartz_jobs` tool
- `dependencies` tool for the library versions in the SBOM
- `compare_config` tool for the differences between two applications
- Prompts `troubleshoot`, `failing_request`, `memory_leak` and `security_review`
- `security` and `diagnose` report authorization rules that never apply, `security` lists the endpoints an anonymous user can call and `simulate_request` names the rule that decides, this needs spring-security-inspector 1.0
- `metrics` can watch a metric for some seconds and reports the change, e.g. requests per second
- `compare_dependencies` tool for the library versions of two applications
- `compare_security` tool for who may call which endpoint in two applications, needs spring-security-inspector 1.0
- `--ca-cert` for applications with a certificate from a private CA
- `--check` prints which tools work with an application and what the others need
- `http_exchanges` hides the values of query parameters such as `token` or `api_key`
- Tools tell the client whether they only read, so it can run them without asking

## 0.5.0

- `--config sprig.toml` to list applications with their own credentials
- Applications configured twice are rejected
- `--http 127.0.0.1:3000` serves MCP over streamable HTTP, `--allowed-host` for other host names
- `--http-token` to require a bearer token, and `/healthz` for health checks
- Dockerfile that serves MCP over HTTP on port 3000
- `logfile` tool
- `info` tool for the build version, Git commit and Java version
- `startup` tool for the slowest startup steps
- `health` answers with one line per component instead of JSON
- Requests give up after 30 seconds, `--timeout` to change that

## 0.4.0

- `set_log_level`, only available with `--allow-writes`
- `scheduled_tasks` tool
- `migrations` tool for Flyway and Liquibase
- `http_exchanges` tool for recent requests
- `thread_dump` tool with deadlock detection
- `caches` tool, and `evict_cache` with `--allow-writes`

## 0.3.0

- Homebrew tap: `brew install nyszyedel/tap/sprig-mcp`
- Several applications at once with `--app name=url`
- Basic and bearer authentication for secured Actuator endpoints

## 0.2.0

- `security` and `simulate_request` tools for spring-security-inspector
- `metrics` and `loggers` tools

## 0.1.0

- First release with `health`, `mappings`, `beans`, `config` and `conditions`
