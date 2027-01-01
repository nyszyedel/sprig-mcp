# sprig-mcp

[![CI](https://github.com/nyszyedel/sprig-mcp/actions/workflows/ci.yml/badge.svg)](https://github.com/nyszyedel/sprig-mcp/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/nyszyedel/sprig-mcp)](https://github.com/nyszyedel/sprig-mcp/releases/latest)

MCP server that lets AI agents inspect a running Spring Boot application through its Actuator endpoints.

A single binary, no JVM or Node.js needed.

![Claude Code uses sprig-mcp to find out why a normal user can delete an admin endpoint](demo/sprig.gif)

## Tools

| Tool | Actuator endpoint | What it answers |
|---|---|---|
| `diagnose` | several | What is wrong with the application? Failing components, requests and jobs, deadlocks, a full heap, overloaded thread pools, expired certificates, dangerous settings, logged errors |
| `health` | `/health` | Is the application up, which component is down? |
| `info` | `/info` | Which version and commit of the application runs, on which Java? |
| `mappings` | `/mappings` | Which HTTP endpoints exist and which controller method handles them? |
| `beans` | `/beans` | Which beans match a name or class, what do they depend on and who uses them? |
| `config` | `/env` | Which value does a property have, where does it come from and what does it override? What is the default if nothing sets it? |
| `changes` | `/info`, `/mappings`, `/env`, `/sbom/application`, `/securityfilterchains` | What did a restart or deployment change? Call it before and after |
| `compare_config` | `/env` | Which properties differ between two applications, e.g. staging and production? Only with several `--app` |
| `conditions` | `/conditions` | Why is an auto-configuration or bean method active or not? |
| `metrics` | `/metrics` or `/prometheus` | Which metrics exist, what are their current values and how fast do they change? |
| `slow_endpoints` | `/metrics` | Which endpoints are slow, take most of the time or fail? With `outgoing`, which other service is slow? With `seconds`, what is slow right now? |
| `memory` | `/metrics` | How full is the heap, what uses memory outside of it and how long does the garbage collector pause the application? |
| `connection_pools` | `/metrics` | Are all database connections in use, who waits for one and how long are they held? |
| `thread_pools` | `/metrics` | Are the threads of the web server or of `@Async` and `@Scheduled` busy, which tasks wait and why does a pool not grow? |
| `loggers` | `/loggers` | Which log level does a logger have and is it configured or inherited? |
| `scheduled_tasks` | `/scheduledtasks` | When does a scheduled job run and did its last run fail? |
| `quartz_jobs` | `/quartz` | Which Quartz jobs exist, when do they run and is a trigger paused? |
| `http_exchanges` | `/httpexchanges` | Which recent requests failed or were slow? |
| `audit_events` | `/auditevents` | Who failed to log in or was denied access, how often and why? |
| `migrations` | `/flyway`, `/liquibase` | Which schema version is the database on and which migrations are pending? |
| `logfile` | `/logfile` | What did the application log last, and which lines mention an error or class? |
| `exceptions` | `/logfile` | Which exceptions occur, how often, and where in the code? |
| `startup` | `/startup` | Why does the application start slowly, which beans take long to create? |
| `dependencies` | `/sbom/application` | Which version of a library runs, and which dependency brings it in? |
| `compare_mappings` | `/mappings` | Which HTTP endpoints does only one of two applications have? Only with several `--app` |
| `compare_dependencies` | `/sbom/application` | Which library versions differ between two applications? Only with several `--app` |
| `compare_security` | `/securityfilterchains` | Which endpoints are open or have other rules in one of two applications? Only with several `--app`, needs [spring-security-inspector](https://github.com/nyszyedel/spring-security-inspector) 1.0 |
| `vulnerabilities` | `/sbom/application`, osv.dev | Which libraries have known CVEs and which version fixes them? Only with `--osv` |
| `thread_dump` | `/threaddump` | Why does the application hang: which threads are deadlocked or wait for which lock? |
| `profile` | `/threaddump` | Which methods use the CPU or wait right now? Samples for some seconds, without an agent in the application |
| `heap_histogram` | `/heapdump` | Which classes fill the memory, and which grew since the last call? Only with `--allow-heap-dump` |
| `gateway_routes` | `/gateway/routes` | Which route of a Spring Cloud Gateway takes a request and where does it go? Which routes are never used? |
| `circuit_breakers` | `/circuitbreakers`, `/circuitbreakerevents` | Which circuit breaker of Resilience4j rejects calls, since when and because of which error? |
| `kafka_consumers` | `/metrics` | How many records are the Kafka consumers behind, and do they catch up? |
| `modules` | `/modulith` | Which modules of a Spring Modulith application use each other, and how? |
| `sessions` | `/sessions` | Which sessions does a user have, and when do they end? For applications with Spring Session |
| `integration_flows` | `/integrationgraph` | Which way does a message take through Spring Integration, and where does it fail? |
| `caches` | `/caches`, `/metrics` | Which caches exist, which cache manager and store do they use, and how often does a read find a value? |
| `security` | `/securityfilterchains` | Which filter chains and authorization rules exist, which chains are never reached, which method security annotations are not checked, which endpoints are open? |
| `simulate_request` | `/securityfilterchains/{path}` | Which chain handles a request and is it granted for these roles? With an origin: does CORS block it, and why? |
| `explain_request` | `/mappings`, `/securityfilterchains/{path}`, `/metrics` | Why does this request fail? Controller method or 404/405, security decision, CSRF, past requests |
| `set_log_level` | `POST /loggers/{name}` | Turn on DEBUG for a logger while investigating, only with `--allow-writes` |
| `evict_cache` | `DELETE /caches/{name}` | Clear a cache to rule out stale entries, only with `--allow-writes` |
| `refresh_config` | `POST /refresh` | Read the configuration again in an application with Spring Cloud, only with `--allow-writes` |

`security` and `simulate_request` need [spring-security-inspector](https://github.com/nyszyedel/spring-security-inspector) in the application, `explain_request` shows more with it. `http_exchanges` needs an `HttpExchangeRepository` bean, e.g. `InMemoryHttpExchangeRepository`, otherwise Spring Boot does not record requests. `audit_events` needs an `AuditEventRepository` bean the same way, e.g. `InMemoryAuditEventRepository`. `startup` needs a `BufferingApplicationStartup` on the `SpringApplication`. `circuit_breakers` needs `resilience4j-spring-boot3` or `resilience4j-spring-boot4`. `gateway_routes` needs Spring Cloud Gateway with `management.endpoint.gateway.access=read-only`. `dependencies` needs an SBOM, which Spring Boot packages when the build applies the CycloneDX plugin. `logfile` and `exceptions` need `logging.file.name` or `logging.file.path`, and pass log lines to the agent as they are, so check that the log contains no secrets.

From version 2.0 on, sprig-mcp offers only the tools the application can answer, so an agent does not carry the descriptions of 36 tools for an application without Kafka, Quartz or a gateway. It asks the Actuator once when it starts and names the tools it left out to the agent. After you expose more endpoints, restart sprig-mcp. If an application is not running yet, or with `--all-tools`, it offers everything.

## Prompts

MCP clients offer these as commands, in Claude Code for example `/mcp__sprig__troubleshoot`:

| Prompt | What it does |
|---|---|
| `troubleshoot` | Finds out what is wrong with the application, starting with `diagnose` |
| `failing_request` | Finds out why a request fails, e.g. `/mcp__sprig__failing_request POST /api/orders` |
| `slow_application` | Finds out where the time goes, in the code, the database or a lock |
| `memory_leak` | Compares heap histograms to find the class that grows |
| `security_review` | Looks for open endpoints, unreachable filter chains and unchecked annotations |

## How it works

sprig-mcp runs next to your MCP client and talks to the application only over its Actuator HTTP endpoints. Nothing else is contacted, unless you start it with `--osv`. It turns each JSON response into a short text summary, so the agent gets the relevant lines instead of thousands of beans or properties.

## Example questions

- Something is wrong with the application, where do I start?
- Why does `/api/orders` return 403 for a user with `ROLE_USER`?
- Which bean implements `PaymentService` and where does it come from?
- Why is `DataSourceAutoConfiguration` not active?
- Which value does `spring.datasource.url` have and which file sets it?
- What is configured differently in staging and production?
- Does the application contain a vulnerable version of `jackson-databind`?
- Which beans make the application start slowly?
- Is there a memory leak, and which class grows?
- How many requests did `/api/orders` get and how slow were they?

## Requirements

- A Spring Boot application with `spring-boot-starter-actuator`
- The endpoints the tools use exposed over HTTP, see below

## Install

With Homebrew:

```bash
brew install nyszyedel/tap/sprig-mcp
```

macOS and Linux without Homebrew:

```bash
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/nyszyedel/sprig-mcp/releases/latest/download/sprig-mcp-installer.sh | sh
```

Windows:

```powershell
powershell -ExecutionPolicy Bypass -c "irm https://github.com/nyszyedel/sprig-mcp/releases/latest/download/sprig-mcp-installer.ps1 | iex"
```

Or download a binary from the [releases](https://github.com/nyszyedel/sprig-mcp/releases), or build it from source with `cargo install sprig-mcp --locked`. For the latest changes that are not released yet use `cargo install --git https://github.com/nyszyedel/sprig-mcp`.

In the [MCP Registry](https://registry.modelcontextprotocol.io) from version 0.8.0 on: `mcp-name: io.github.nyszyedel/sprig-mcp`

## Usage

Add it to Claude Code:

```bash
claude mcp add sprig -- sprig-mcp --url http://localhost:8080/actuator
```

To see first which tools work with your application and what the others need:

```bash
sprig-mcp --check --url http://localhost:8080/actuator
```

`--diagnose` prints what the `diagnose` tool finds, without an MCP client. It fails if there is a problem, so a pipeline can check a deployment with it:

```bash
sprig-mcp --diagnose --url https://staging.example.com/actuator
```

A problem that you know and accept does not have to fail the pipeline. Leave it out with a part of its text, as often as you need: `--ignore "mail is DOWN"`.

For a script of your own, `--format json` prints the problems as JSON.

Right after a deployment add `--wait 120` to give the application up to two minutes to start.

To see what a deployment changed, save the state before and compare it afterwards. It shows the new version, endpoints that are new or gone, other security rules, other configuration and other library versions:

```bash
sprig-mcp --snapshot before.json --url https://staging.example.com/actuator
sprig-mcp --changes-since before.json --url https://staging.example.com/actuator
```

The file contains the property values the application shows, so treat it like a configuration file with secrets.

In GitHub Actions, from version 0.8.0 on:

```yaml
- uses: nyszyedel/sprig-mcp@v2.0.0
  with:
    url: https://staging.example.com/actuator
    token: ${{ secrets.ACTUATOR_TOKEN }}
```

Or add it to any other MCP client, for example Cursor's `mcp.json`:

```json
{
  "mcpServers": {
    "sprig": {
      "command": "sprig-mcp",
      "args": ["--url", "http://localhost:8080/actuator"]
    }
  }
}
```

For VS Code, add it to `.vscode/mcp.json`:

```json
{
  "servers": {
    "sprig": {
      "command": "sprig-mcp",
      "args": ["--url", "http://localhost:8080/actuator"]
    }
  }
}
```

For Claude Desktop, add the same entry to `claude_desktop_config.json` with the full path to the binary, e.g. `/opt/homebrew/bin/sprig-mcp`.

To inspect several applications at once, for example the services of a microservice setup, name each one:

```bash
claude mcp add sprig -- sprig-mcp --app orders=http://localhost:8080/actuator --app billing=http://localhost:8081/actuator
```

Every tool then takes an `app` parameter. Without it, the first application is used.

For more than a few applications, or when they need different credentials, list them in a TOML file instead, see [`sprig.example.toml`](sprig.example.toml):

```toml
[[app]]
name = "orders"
url = "http://localhost:8080/actuator"

[[app]]
name = "billing"
url = "https://staging.example.com/billing/actuator"
username = "admin"
password_env = "BILLING_PASSWORD"
```

```bash
claude mcp add sprig -- sprig-mcp --config /path/to/sprig.toml
```

Each application can have `username` and `password`, or `token`. Write `password_env` or `token_env` instead to read the secret from an environment variable, so the file can be shared. Applications without credentials use the ones given on the command line. `--config` replaces `--app` and `--url`, and can also be set with `SPRIG_CONFIG`.

To share one sprig-mcp with several clients, or to run it next to the application in a container, serve it over streamable HTTP instead of stdio:

```bash
sprig-mcp --http 127.0.0.1:3000 --url http://localhost:8080/actuator
```

```bash
claude mcp add --transport http sprig http://localhost:3000/mcp
```

The server only answers requests for `localhost`. Add the host names clients use with `--allowed-host`, e.g. `--allowed-host sprig` in Docker Compose. By default the endpoint has no authentication, so keep it on localhost or set a token with `SPRIG_HTTP_TOKEN`, which clients send as a bearer token:

```bash
claude mcp add --transport http sprig http://localhost:3000/mcp --header "Authorization: Bearer $SPRIG_HTTP_TOKEN"
```

On an address other than localhost, `--allow-writes` only works together with a token. sprig-mcp does not encrypt connections, so put a TLS proxy in front of it outside a private network. `/healthz` answers `ok` without a token, for container health checks.

The [`Dockerfile`](Dockerfile) builds an image that listens on port 3000:

```yaml
services:
  sprig:
    build: https://github.com/nyszyedel/sprig-mcp.git
    command: ["--url", "http://orders:8080/actuator"]
    ports:
      - "127.0.0.1:3000:3000"
```

The application needs the endpoints exposed, for example in `application.properties`:

```properties
management.endpoints.web.exposure.include=health,info,mappings,beans,env,configprops,conditions,metrics,loggers,scheduledtasks,quartz,gateway,circuitbreakers,circuitbreakerevents,caches,threaddump,startup,sbom,httpexchanges,auditevents,logfile,modulith,sessions,integrationgraph,flyway,liquibase,securityfilterchains
```

If your application only exposes `prometheus` in production, `metrics`, `slow_endpoints` and `diagnose` read the metrics from there.

Tomcat reports its busy threads only with this property, `diagnose` uses it to tell that an application is overloaded:

```properties
server.tomcat.mbeanregistry.enabled=true
```

If the Actuator endpoints are secured, pass credentials as environment variables, so they do not show up in the process list:

```bash
claude mcp add sprig -e SPRIG_USERNAME=admin -e SPRIG_PASSWORD=secret -- sprig-mcp --url https://staging.example.com/actuator
```

| Option | Environment variable | Use |
|---|---|---|
| `--username`, `--password` | `SPRIG_USERNAME`, `SPRIG_PASSWORD` | HTTP basic authentication |
| `--token` | `SPRIG_TOKEN` | Bearer token, e.g. a JWT |
| `--config` | `SPRIG_CONFIG` | TOML file with the applications and their credentials |
| `--ca-cert` | `SPRIG_CA_CERT` | PEM file with the certificate of a private CA. Certificates the operating system trusts work without it |
| `--timeout` | `SPRIG_TIMEOUT` | Seconds to wait for an answer of the application, 30 by default |
| `--ignore` | `SPRIG_IGNORE` | Text of a known problem that `--diagnose` leaves out, one per line in the variable |
| `--http` | `SPRIG_HTTP` | Serve MCP over streamable HTTP on this address |
| `--allowed-host` | `SPRIG_ALLOWED_HOSTS` | Extra host names the HTTP server answers to, comma-separated in the variable |
| `--http-token` | `SPRIG_HTTP_TOKEN` | Bearer token that HTTP clients have to send |

All tools only read, unless sprig-mcp is started with `--allow-writes`. That adds `set_log_level`, which changes log levels in the running application until it restarts, `evict_cache`, which clears a cache, and `refresh_config`, which makes an application with Spring Cloud read its configuration again. If the application uses Spring Security, the Actuator endpoints also need CSRF protection disabled for POST and DELETE requests.

`vulnerabilities` is only offered with `--osv`, because it sends the names and versions of the libraries to [osv.dev](https://osv.dev). Libraries with the same group as the application are left out, as they are usually private.

`heap_histogram` is only offered with `--allow-heap-dump`, because the application pauses while it writes the heap dump. sprig-mcp counts the objects while it downloads the dump, does not store it and reports only class names and numbers. Spring Boot disables the endpoint by default:

```properties
management.endpoint.heapdump.access=unrestricted
management.endpoints.web.exposure.include=...,heapdump
```

Property values are masked by default. To let the agent see them:

```properties
management.endpoint.env.show-values=always
```

`diagnose` needs them as well to find dangerous settings, for example `spring.jpa.hibernate.ddl-auto=create` with a real database.

## Troubleshooting

| Error | Cause |
|---|---|
| `returned 404` | The endpoint is not in `management.endpoints.web.exposure.include` |
| `returned 302` or `401` | The Actuator endpoints need authentication, start with `--username`/`--password` or `--token` |
| `Spring Security rejected the change` | POST and DELETE requests to Actuator need CSRF protection disabled |
| `The certificate is not trusted` | The application uses a private CA, pass its certificate with `--ca-cert` |
| `did not answer within` | The application hangs or the endpoint is slow, raise `--timeout` |
| `cannot reach` | The application is not running or `--url` points to the wrong port |

## Changelog

See [CHANGELOG.md](CHANGELOG.md).

## License

Apache-2.0
