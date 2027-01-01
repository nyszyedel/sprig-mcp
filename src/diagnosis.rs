use std::{fmt, time::Duration};

use anyhow::bail;
use clap::ValueEnum;
use serde::Serialize;
use serde_json::Value;
use tokio::time::{Instant, sleep};

use crate::{
    actuator::Actuator, breakers, certificates, config, exceptions, gateway, health, httpexchanges,
    integration, kafka, metrics, migrations, scheduledtasks, security, server::App, threaddump,
};

const HEALTHY: &str = "No problems found.";
const NO_ANSWER: &str = "If the application is running, probably all of its request threads are busy or it is out of memory. With its own management.server.port, Actuator still answers then. Without it, jstack shows what the threads are doing.";
const HEAP_LIMIT: f64 = 0.9;
const FILES_LIMIT: f64 = 0.8;
const THREADS_LIMIT: f64 = 0.9;
const GC_LIMIT: f64 = 0.2;
const QUEUE_LIMIT: f64 = 100.0;
const BETWEEN_TRIES: Duration = Duration::from_secs(2);
const BETWEEN_DUMPS: Duration = Duration::from_millis(500);
/// A task may keep others waiting for a moment.
const BETWEEN_TASKS: Duration = Duration::from_secs(2);

/// One part of the application and the problems found there, or why it could not be checked.
struct Check {
    name: &'static str,
    result: Result<Vec<String>, String>,
}

#[derive(Debug, PartialEq, Serialize)]
struct Problem {
    check: &'static str,
    problem: String,
}

/// What the diagnosis of one application found.
#[derive(Debug, Default, Serialize)]
pub struct Report {
    problems: Vec<Problem>,
    /// How many problems were left out because they are known.
    ignored: usize,
    checked: Vec<&'static str>,
    not_checked: Vec<&'static str>,
}

impl Report {
    fn of(checks: Vec<Check>) -> Self {
        let mut report = Self::default();
        for check in checks {
            match check.result {
                Ok(problems) => {
                    report.checked.push(check.name);
                    report
                        .problems
                        .extend(problems.into_iter().map(|problem| Problem {
                            check: check.name,
                            problem,
                        }));
                }
                Err(_) => report.not_checked.push(check.name),
            }
        }
        report
    }

    /// Leaves out the problems whose line contains one of the texts, ignoring case.
    fn ignoring(mut self, known: &[String]) -> Self {
        let before = self.problems.len();
        self.problems.retain(|Problem { check, problem }| {
            let line = format!("{check}: {problem}").to_lowercase();
            !known.iter().any(|text| line.contains(&text.to_lowercase()))
        });
        self.ignored = before - self.problems.len();
        self
    }
}

impl fmt::Display for Report {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.problems.len() {
            0 => writeln!(formatter, "{HEALTHY}")?,
            1 => writeln!(formatter, "1 problem found:")?,
            count => writeln!(formatter, "{count} problems found:")?,
        }
        for Problem { check, problem } in &self.problems {
            writeln!(formatter, "- {check}: {problem}")?;
        }
        if self.ignored > 0 {
            writeln!(formatter, "Ignored, because known: {}.", self.ignored)?;
        }
        write!(formatter, "Checked: {}.", self.checked.join(", "))?;
        if !self.not_checked.is_empty() {
            write!(
                formatter,
                "\nNot checked, the application does not have it, expose it or show its values: {}.",
                self.not_checked.join(", ")
            )?;
        }
        Ok(())
    }
}

/// How `--diagnose` prints what it found.
#[derive(Debug, Default, Clone, Copy, PartialEq, ValueEnum)]
pub enum Format {
    /// For people.
    #[default]
    Text,
    /// For scripts.
    Json,
    /// Annotations that GitHub shows on the page of a workflow run.
    Github,
}

/// The diagnosis of an application, or why there is none.
#[derive(Serialize)]
struct Diagnosis<'a> {
    app: &'a str,
    url: &'a str,
    #[serde(flatten)]
    report: Option<Report>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

impl Diagnosis<'_> {
    fn is_healthy(&self) -> bool {
        self.report
            .as_ref()
            .is_some_and(|report| report.problems.is_empty())
    }

    fn text(&self) -> String {
        let result = match (&self.report, &self.error) {
            (Some(report), _) => report.to_string(),
            (None, error) => error.clone().unwrap_or_default(),
        };
        format!("{} ({})\n{result}\n", self.app, self.url)
    }

    fn annotations(&self) -> Vec<String> {
        let problems = self.report.iter().flat_map(|report| &report.problems);
        problems
            .map(|Problem { check, problem }| format!("{check}: {problem}"))
            .chain(self.error.clone())
            .map(|text| {
                // https://docs.github.com/actions/reference/workflow-commands-for-github-actions
                let text = text
                    .replace('%', "%25")
                    .replace('\r', "%0D")
                    .replace('\n', "%0A");
                format!("::error title={}::{text}", self.app)
            })
            .collect()
    }
}

/// Prints the problems of each application, for scripts that check a deployment. All applications share the time to wait.
pub async fn print(
    apps: &[App],
    wait: Duration,
    known: &[String],
    format: Format,
) -> anyhow::Result<()> {
    let deadline = Instant::now() + wait;
    for app in apps {
        wait_until_up(&app.actuator, deadline).await;
    }
    let mut diagnoses = Vec::new();
    for app in apps {
        let (report, error) = match run(&app.actuator).await {
            Ok(report) => (Some(report.ignoring(known)), None),
            Err(error) => (None, Some(error)),
        };
        diagnoses.push(Diagnosis {
            app: &app.name,
            url: &app.url,
            report,
            error,
        });
    }
    println!("{}", output(&diagnoses, format)?);
    let unhealthy: Vec<&str> = diagnoses
        .iter()
        .filter(|diagnosis| !diagnosis.is_healthy())
        .map(|diagnosis| diagnosis.app)
        .collect();
    if !unhealthy.is_empty() {
        bail!("problems in {}", unhealthy.join(", "));
    }
    Ok(())
}

fn output(diagnoses: &[Diagnosis], format: Format) -> anyhow::Result<String> {
    let texts = diagnoses.iter().map(Diagnosis::text);
    Ok(match format {
        Format::Text => texts.collect::<Vec<_>>().join("\n"),
        Format::Json => serde_json::to_string_pretty(diagnoses)?,
        Format::Github => texts
            .chain(diagnoses.iter().flat_map(Diagnosis::annotations))
            .collect::<Vec<_>>()
            .join("\n"),
    })
}

/// Gives up at the deadline without an error, the report says then what is wrong.
async fn wait_until_up(actuator: &Actuator, deadline: Instant) {
    while Instant::now() < deadline {
        match actuator.get("health").await {
            Ok(health) if health["status"] == "UP" => return,
            // A wrong password does not get right by waiting.
            Err(error) if error.to_string().contains("returned 401") => return,
            _ => {}
        }
        sleep(BETWEEN_TRIES.min(deadline.saturating_duration_since(Instant::now()))).await;
    }
}

pub async fn run(actuator: &Actuator) -> Result<Report, String> {
    let health = actuator.get("health").await;
    if let Err(error) = &health
        && !error.to_string().contains("returned 404")
    {
        let error = format!("{error:#}");
        if error.contains("did not answer within") {
            return Err(format!("{error}\n{NO_ANSWER}"));
        }
        return Err(error);
    }
    // Before the other checks, because their parallel requests occupy threads too.
    let request_threads = request_threads(actuator).await;
    let (
        threads,
        exchanges,
        failures,
        tasks,
        flyway,
        chains,
        memory,
        collector,
        executors,
        connections,
        files,
        certificates,
        settings,
        routes,
        circuit_breakers,
        consumers,
        flows,
        log,
    ) = tokio::join!(
        threads(actuator),
        actuator.get("httpexchanges"),
        server_errors(actuator),
        scheduled_tasks(actuator),
        actuator.get("flyway"),
        actuator.get("securityfilterchains"),
        heap(actuator),
        gauge(actuator, "jvm.gc.overhead", &[]),
        executors(actuator),
        connections(actuator),
        open_files(actuator),
        certificates::problems(actuator),
        settings(actuator),
        gateway::fetch(actuator),
        breakers::fetch(actuator),
        kafka::problems(actuator),
        actuator.get("integrationgraph"),
        logged_errors(actuator),
    );
    let check = |name, result: anyhow::Result<Value>, problems: fn(&Value) -> Vec<String>| Check {
        name,
        result: result
            .map(|value| problems(&value))
            .map_err(|error| format!("{error:#}")),
    };
    let mut checks = vec![
        check("health", health, health::problems),
        Check {
            name: "threads",
            result: threads,
        },
        Check {
            name: "request threads",
            result: request_threads,
        },
        Check {
            name: "async tasks",
            result: executors,
        },
        check("recent requests", exchanges, httpexchanges::problems),
        Check {
            name: "all requests",
            result: failures.map(|failures| {
                positive(
                    failures,
                    "requests failed with a server error since the start, see slow_endpoints",
                )
            }),
        },
        Check {
            name: "scheduled tasks",
            result: tasks,
        },
        check("Flyway migrations", flyway, migrations::problems),
        check("Spring Security", chains, security::problems),
        Check {
            name: "heap",
            result: memory.map(|(used, max)| heap_problem(used, max).into_iter().collect()),
        },
        Check {
            name: "garbage collection",
            result: collector.map(|share| gc_problem(share).into_iter().collect()),
        },
        Check {
            name: "database connections",
            result: connections,
        },
        Check {
            name: "open files",
            result: files,
        },
        Check {
            name: "certificates",
            result: certificates,
        },
        Check {
            name: "settings",
            result: settings,
        },
        Check {
            name: "logged errors",
            result: log,
        },
    ];
    // Few applications have these, so the others do not hear that they are missing.
    if let Ok(routes) = routes {
        checks.push(Check {
            name: "gateway routes",
            result: Ok(gateway::problems(&routes)),
        });
    }
    if let Ok(flows) = flows {
        checks.push(Check {
            name: "integration flows",
            result: Ok(integration::problems(&flows)),
        });
    }
    if let Some(problems) = consumers {
        checks.push(Check {
            name: "Kafka consumers",
            result: Ok(problems),
        });
    }
    if let Ok(circuit_breakers) = circuit_breakers {
        let events = breakers::events(actuator).await;
        checks.push(Check {
            name: "circuit breakers",
            result: Ok(breakers::problems(&circuit_breakers, &events)),
        });
    }
    Ok(Report::of(checks))
}

async fn scheduled_tasks(actuator: &Actuator) -> Result<Vec<String>, String> {
    let tasks = async || {
        actuator
            .get("scheduledtasks")
            .await
            .map_err(|error| format!("{error:#}"))
    };
    let first = tasks().await?;
    let mut problems = scheduledtasks::problems(&first);
    if scheduledtasks::has_waiting(&first) {
        tokio::time::sleep(BETWEEN_TASKS).await;
        problems.extend(scheduledtasks::starved(&first, &tasks().await?));
    }
    Ok(problems)
}

async fn threads(actuator: &Actuator) -> Result<Vec<String>, String> {
    let dump = async || {
        actuator
            .get("threaddump")
            .await
            .map_err(|error| format!("{error:#}"))
    };
    let first = dump().await?;
    if threaddump::blocked(&first).is_empty() {
        return Ok(Vec::new());
    }
    tokio::time::sleep(BETWEEN_DUMPS).await;
    Ok(threaddump::problems(&first, &dump().await?))
}

async fn heap(actuator: &Actuator) -> Result<(f64, f64), String> {
    let heap = [("tag", "area:heap")];
    tokio::try_join!(
        gauge(actuator, "jvm.memory.used", &heap),
        gauge(actuator, "jvm.memory.max", &heap)
    )
}

/// New requests wait once all threads of the web server are busy. Tomcat only reports them with
/// `server.tomcat.mbeanregistry.enabled=true`.
async fn request_threads(actuator: &Actuator) -> Result<Vec<String>, String> {
    let (busy, server) = match gauge(actuator, "tomcat.threads.busy", &[]).await {
        Ok(busy) => (busy, "tomcat"),
        Err(_) => (gauge(actuator, "jetty.threads.busy", &[]).await?, "jetty"),
    };
    let max = gauge(actuator, &format!("{server}.threads.config.max"), &[]).await?;
    if busy > 1.0 && max > 0.0 && busy / max >= THREADS_LIMIT {
        return Ok(vec![format!(
            "{busy} of {max} threads are busy, further requests have to wait, see profile and slow_endpoints"
        )]);
    }
    Ok(Vec::new())
}

async fn executors(actuator: &Actuator) -> Result<Vec<String>, String> {
    let queued = actuator
        .get_with("metrics", &["executor.queued"], &[])
        .await
        .map_err(|error| format!("{error:#}"))?;
    let mut problems = Vec::new();
    for name in metrics::tag_values(&queued, "name") {
        let tag = format!("name:{name}");
        let tags = [("tag", tag.as_str())];
        let (queued, remaining, active, core) = tokio::try_join!(
            gauge(actuator, "executor.queued", &tags),
            gauge(actuator, "executor.queue.remaining", &tags),
            gauge(actuator, "executor.active", &tags),
            gauge(actuator, "executor.pool.core", &tags),
        )?;
        problems.extend(executor_problem(&name, queued, remaining, active, core));
    }
    Ok(problems)
}

/// The queue of a scheduler also holds tasks that are not due yet, so its threads must be busy as well.
fn executor_problem(
    name: &str,
    queued: f64,
    remaining: f64,
    active: f64,
    core: f64,
) -> Option<String> {
    let full = queued > 0.0 && remaining == 0.0;
    if active < core || !(full || queued >= QUEUE_LIMIT) {
        return None;
    }
    let consequence = if full {
        ", its queue is full and further tasks can be rejected"
    } else {
        ""
    };
    Some(format!(
        "{queued} tasks wait in {name} while all of its {active} threads are busy{consequence}, see thread_pools"
    ))
}

/// The exceptions in the log, or only the number of errors if the log is not exposed or has no stack traces.
async fn logged_errors(actuator: &Actuator) -> Result<Vec<String>, String> {
    let (log, errors) = tokio::join!(
        actuator.tail("logfile", exceptions::LOG_BYTES),
        gauge(actuator, "logback.events", &[("tag", "level:error")]),
    );
    let found = log.map(|log| exceptions::problems(&log, ""));
    match (found, errors) {
        (Ok(found), errors) if !found.is_empty() || errors.is_err() => Ok(found),
        (_, errors) => errors.map(|errors| {
            positive(
                errors,
                "errors logged since the start, see logfile with filter ERROR",
            )
        }),
    }
}

async fn settings(actuator: &Actuator) -> Result<Vec<String>, String> {
    let env = actuator
        .get("env")
        .await
        .map_err(|error| format!("{error:#}"))?;
    config::problems(&env)
}

async fn connections(actuator: &Actuator) -> Result<Vec<String>, String> {
    let (waiting, timeouts) = tokio::join!(
        gauge(actuator, "hikaricp.connections.pending", &[]),
        gauge(actuator, "hikaricp.connections.timeout", &[]),
    );
    let mut problems = positive(
        waiting?,
        "threads wait for a database connection, see connection_pools and thread_dump",
    );
    problems.extend(positive(
        timeouts.unwrap_or_default(),
        "times no database connection was free in time since the start, the pool is too small or connections are held too long",
    ));
    Ok(problems)
}

/// Applications that do not close files or sockets reach the limit of the operating system at some point.
async fn open_files(actuator: &Actuator) -> Result<Vec<String>, String> {
    let (open, max) = tokio::try_join!(
        gauge(actuator, "process.files.open", &[]),
        gauge(actuator, "process.files.max", &[]),
    )?;
    if max > 0.0 && open / max > FILES_LIMIT {
        return Ok(vec![format!(
            "{open} of {max} possible files and sockets are open, look for ones that are not closed"
        )]);
    }
    Ok(Vec::new())
}

async fn server_errors(actuator: &Actuator) -> Result<f64, String> {
    let requests = actuator
        .get_with("metrics", &["http.server.requests"], &[])
        .await
        .map_err(|error| format!("{error:#}"))?;
    let failed = "SERVER_ERROR".to_owned();
    if !metrics::tag_values(&requests, "outcome").contains(&failed) {
        return Ok(0.0);
    }
    let tag = format!("outcome:{failed}");
    gauge(actuator, "http.server.requests", &[("tag", &tag)]).await
}

async fn gauge(actuator: &Actuator, name: &str, tags: &[(&str, &str)]) -> Result<f64, String> {
    let metric = actuator
        .get_with("metrics", &[name], tags)
        .await
        .map_err(|error| format!("{error:#}"))?;
    metric["measurements"][0]["value"]
        .as_f64()
        .ok_or_else(|| format!("{name} has no value"))
}

fn heap_problem(used: f64, max: f64) -> Option<String> {
    let share = used / max;
    (max > 0.0 && share > HEAP_LIMIT).then(|| {
        format!(
            "{:.0} % of the maximum heap is used, see memory",
            share * 100.0
        )
    })
}

fn gc_problem(share: f64) -> Option<String> {
    (share > GC_LIMIT).then(|| {
        format!(
            "{:.0} % of the CPU time goes into garbage collection, the heap is too small or something fills it, see memory",
            share * 100.0
        )
    })
}

fn positive(count: f64, problem: &str) -> Vec<String> {
    if count > 0.0 {
        vec![format!("{count} {problem}")]
    } else {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use wiremock::{Mock, MockServer, ResponseTemplate, matchers::path};

    use super::*;
    use crate::actuator::Auth;

    async fn answer(server: &MockServer, endpoint: &str, body: Value) {
        Mock::given(path(format!("/actuator/{endpoint}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .mount(server)
            .await;
    }

    async fn diagnose(server: &MockServer) -> Result<String, String> {
        let url = format!("{}/actuator", server.uri());
        run(&Actuator::new(&url, Auth::None).unwrap())
            .await
            .map(|report| report.to_string())
    }

    async fn waited(server: &MockServer, seconds: u64) -> Duration {
        let url = format!("{}/actuator", server.uri());
        let start = Instant::now();
        let deadline = start + Duration::from_secs(seconds);
        wait_until_up(&Actuator::new(&url, Auth::None).unwrap(), deadline).await;
        start.elapsed()
    }

    #[tokio::test]
    async fn waits_until_the_application_is_up() {
        let server = MockServer::start().await;
        Mock::given(path("/actuator/health"))
            .respond_with(ResponseTemplate::new(503).set_body_json(json!({ "status": "DOWN" })))
            .up_to_n_times(1)
            .mount(&server)
            .await;
        answer(&server, "health", json!({ "status": "UP" })).await;
        let time = waited(&server, 60).await;
        assert!(
            time >= BETWEEN_TRIES && time < 3 * BETWEEN_TRIES,
            "{time:?}"
        );
    }

    #[tokio::test]
    async fn stops_waiting_at_the_deadline_and_without_access() {
        let server = MockServer::start().await;
        assert!(waited(&server, 1).await < Duration::from_secs(3));
        Mock::given(path("/actuator/health"))
            .respond_with(ResponseTemplate::new(401))
            .with_priority(1)
            .mount(&server)
            .await;
        assert!(waited(&server, 60).await < Duration::from_secs(3));
    }

    #[tokio::test]
    async fn lists_the_problems_of_every_exposed_endpoint() {
        let server = MockServer::start().await;
        let gauge =
            |value: f64| json!({ "measurements": [{ "statistic": "VALUE", "value": value }] });
        answer(
            &server,
            "health",
            json!({ "status": "DOWN", "components": { "db": { "status": "DOWN" } } }),
        )
        .await;
        answer(&server, "metrics/jvm.memory.used", gauge(95.0)).await;
        answer(&server, "metrics/jvm.memory.max", gauge(100.0)).await;
        answer(&server, "metrics/hikaricp.connections.pending", gauge(4.0)).await;
        answer(&server, "metrics/hikaricp.connections.timeout", gauge(2.0)).await;
        answer(&server, "metrics/process.files.open", gauge(900.0)).await;
        answer(&server, "metrics/process.files.max", gauge(1024.0)).await;
        assert_eq!(
            diagnose(&server).await.unwrap(),
            "5 problems found:\n\
             - health: db is DOWN\n\
             - heap: 95 % of the maximum heap is used, see memory\n\
             - database connections: 4 threads wait for a database connection, see connection_pools and thread_dump\n\
             - database connections: 2 times no database connection was free in time since the start, the pool is too small or connections are held too long\n\
             - open files: 900 of 1024 possible files and sockets are open, look for ones that are not closed\n\
             Checked: health, heap, database connections, open files.\n\
             Not checked, the application does not have it, expose it or show its values: threads, request threads, async tasks, recent requests, all requests, scheduled tasks, Flyway migrations, Spring Security, garbage collection, certificates, settings, logged errors."
        );
    }

    #[tokio::test]
    async fn reports_a_healthy_application() {
        let server = MockServer::start().await;
        answer(&server, "health", json!({ "status": "UP" })).await;
        answer(&server, "threaddump", json!({ "threads": [] })).await;
        assert!(
            diagnose(&server)
                .await
                .unwrap()
                .starts_with("No problems found.\nChecked: health, threads.\n")
        );
    }

    #[tokio::test]
    async fn names_the_exceptions_in_the_log() {
        let server = MockServer::start().await;
        answer(&server, "health", json!({ "status": "UP" })).await;
        let errors = json!({ "measurements": [{ "statistic": "COUNT", "value": 4.0 }] });
        answer(&server, "metrics/logback.events", errors).await;
        assert!(
            diagnose(&server)
                .await
                .unwrap()
                .contains("- logged errors: 4 errors logged since the start")
        );

        let log = "ERROR failed\ncom.example.OrderException: no stock\n\tat com.example.Orders.find(Orders.java:2)\n";
        Mock::given(path("/actuator/logfile"))
            .respond_with(ResponseTemplate::new(200).set_body_string(log))
            .mount(&server)
            .await;
        assert!(diagnose(&server).await.unwrap().starts_with(
            "1 problem found:\n- logged errors: 1x com.example.OrderException: no stock at com.example.Orders.find(Orders.java:2)\n"
        ));
    }

    #[tokio::test]
    async fn counts_server_errors_without_recorded_requests() {
        let requests = |outcomes: Value| json!({ "measurements": [{ "statistic": "COUNT", "value": 7.0 }], "availableTags": [{ "tag": "outcome", "values": outcomes }] });
        for (outcomes, expected) in [
            (
                json!(["SUCCESS", "SERVER_ERROR"]),
                "1 problem found:\n- all requests: 7 requests failed with a server error",
            ),
            (
                json!(["SUCCESS"]),
                "No problems found.\nChecked: health, all requests.\n",
            ),
        ] {
            let server = MockServer::start().await;
            answer(&server, "health", json!({ "status": "UP" })).await;
            answer(&server, "metrics/http.server.requests", requests(outcomes)).await;
            assert!(diagnose(&server).await.unwrap().starts_with(expected));
        }
    }

    #[tokio::test]
    async fn tells_a_script_which_applications_have_problems() {
        let up = MockServer::start().await;
        answer(&up, "health", json!({ "status": "UP" })).await;
        let down = MockServer::start().await;
        answer(&down, "health", json!({ "status": "DOWN" })).await;
        let app = |name: &str, server: &MockServer| {
            let url = format!("{}/actuator", server.uri());
            App {
                name: name.to_owned(),
                actuator: Actuator::new(&url, Auth::None).unwrap(),
                url,
            }
        };
        assert!(
            print(&[app("orders", &up)], Duration::ZERO, &[], Format::Text)
                .await
                .is_ok()
        );
        let error = print(
            &[app("orders", &up), app("billing", &down)],
            Duration::ZERO,
            &[],
            Format::Text,
        )
        .await
        .unwrap_err();
        assert_eq!(error.to_string(), "problems in billing");
    }

    #[test]
    fn prints_reports_for_scripts_and_github() {
        let diagnosis = |report, error: Option<&str>| Diagnosis {
            app: "orders",
            url: "http://localhost/actuator",
            report,
            error: error.map(str::to_owned),
        };
        let report = Report::of(vec![Check {
            name: "heap",
            result: Ok(vec!["95 % used".to_owned()]),
        }]);
        let diagnoses = [
            diagnosis(Some(report), None),
            diagnosis(None, Some("cannot\nreach")),
        ];
        let json: Value = serde_json::from_str(&output(&diagnoses, Format::Json).unwrap()).unwrap();
        assert_eq!(
            json,
            json!([
                {
                    "app": "orders",
                    "url": "http://localhost/actuator",
                    "problems": [{ "check": "heap", "problem": "95 % used" }],
                    "ignored": 0,
                    "checked": ["heap"],
                    "not_checked": []
                },
                { "app": "orders", "url": "http://localhost/actuator", "error": "cannot\nreach" }
            ])
        );
        assert!(output(&diagnoses, Format::Github).unwrap().ends_with(
            "\n::error title=orders::heap: 95 %25 used\n::error title=orders::cannot%0Areach"
        ));
    }

    #[test]
    fn leaves_out_known_problems() {
        let report = || {
            Report::of(vec![Check {
                name: "health",
                result: Ok(vec!["db is DOWN".to_owned(), "mail is DOWN".to_owned()]),
            }])
        };
        assert_eq!(
            report().ignoring(&["health: MAIL".to_owned()]).to_string(),
            "1 problem found:\n- health: db is DOWN\nIgnored, because known: 1.\nChecked: health."
        );
        assert_eq!(report().ignoring(&["heap".to_owned()]).problems.len(), 2);
    }

    #[tokio::test]
    async fn fails_when_the_application_does_not_answer() {
        let actuator = Actuator::new("http://127.0.0.1:9/actuator", Auth::None).unwrap();
        assert!(
            run(&actuator)
                .await
                .unwrap_err()
                .starts_with("cannot reach")
        );
    }

    #[tokio::test]
    async fn reports_an_overloaded_application() {
        let server = MockServer::start().await;
        let gauge = |value: f64| json!({ "measurements": [{ "statistic": "VALUE", "value": value }], "availableTags": [{ "tag": "name", "values": ["mailExecutor"] }] });
        answer(&server, "health", json!({ "status": "UP" })).await;
        for (metric, value) in [
            ("jetty.threads.busy", 190.0),
            ("jetty.threads.config.max", 200.0),
            ("jvm.gc.overhead", 0.42),
            ("executor.queued", 250.0),
            ("executor.queue.remaining", 1000.0),
            ("executor.active", 8.0),
            ("executor.pool.core", 8.0),
        ] {
            answer(&server, &format!("metrics/{metric}"), gauge(value)).await;
        }
        assert!(diagnose(&server).await.unwrap().starts_with(
            "3 problems found:\n\
             - request threads: 190 of 200 threads are busy, further requests have to wait, see profile and slow_endpoints\n\
             - async tasks: 250 tasks wait in mailExecutor while all of its 8 threads are busy, see thread_pools\n\
             - garbage collection: 42 % of the CPU time goes into garbage collection"
        ));
    }

    #[tokio::test]
    async fn explains_why_a_running_application_may_not_answer() {
        let server = MockServer::start().await;
        Mock::given(path("/actuator/health"))
            .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_secs(5)))
            .mount(&server)
            .await;
        let url = format!("{}/actuator", server.uri());
        let actuator = Actuator::new(&url, Auth::None)
            .unwrap()
            .with_timeout(Duration::from_millis(100));
        assert!(run(&actuator).await.unwrap_err().ends_with(NO_ANSWER));
    }

    #[test]
    fn reports_only_queues_that_do_not_drain() {
        assert_eq!(executor_problem("scheduler", 300.0, 1e9, 0.0, 1.0), None);
        assert_eq!(executor_problem("tasks", 5.0, 1e9, 8.0, 8.0), None);
        assert_eq!(executor_problem("direct", 0.0, 0.0, 8.0, 8.0), None);
        let full = executor_problem("mail", 10.0, 0.0, 2.0, 2.0).unwrap();
        assert!(
            full.ends_with("its queue is full and further tasks can be rejected, see thread_pools")
        );
    }

    #[test]
    fn ignores_an_unlimited_heap() {
        assert_eq!(heap_problem(95.0, -1.0), None);
        assert_eq!(heap_problem(50.0, 100.0), None);
    }
}
