use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use anyhow::Result;
use serde_json::Value;

use crate::{actuator::Actuator, threaddump};

const INTERVAL: Duration = Duration::from_millis(100);
const LIMIT: usize = 10;
/// Packages that are not the application's own code.
const LIBRARIES: [&str; 26] = [
    "java.",
    "javax.",
    "jdk.",
    "sun.",
    "com.sun.",
    "jakarta.",
    "kotlin.",
    "kotlinx.",
    "org.springframework.",
    "org.apache.",
    "org.eclipse.jetty.",
    "io.undertow.",
    "io.netty.",
    "io.micrometer.",
    "reactor.",
    "org.hibernate.",
    "com.zaxxer.",
    "org.postgresql.",
    "com.mysql.",
    "org.h2.",
    "com.fasterxml.",
    "tools.jackson.",
    "ch.qos.logback.",
    "org.slf4j.",
    "org.quartz.",
    "org.aspectj.",
];
/// Native methods that wait although Java calls the thread RUNNABLE.
const WAITING_CALLS: [&str; 9] = [
    "accept",
    "accept0",
    "epollWait",
    "poll",
    "poll0",
    "read0",
    "socketRead0",
    "wait",
    "waitForReferencePendingList",
];

/// How often a place in the code was seen, with the exact lines and the innermost calls.
#[derive(Default)]
struct Spot {
    seen: usize,
    lines: HashMap<String, usize>,
    innermost: HashMap<String, usize>,
}

#[derive(Default)]
struct Profile {
    dumps: usize,
    running: HashMap<String, Spot>,
    waiting: HashMap<String, Spot>,
}

/// Takes thread dumps for a while and shows where the threads were seen most often.
pub async fn run(actuator: &Actuator, duration: Duration) -> Result<String> {
    let start = Instant::now();
    let mut profile = Profile::default();
    while profile.dumps == 0 || start.elapsed() < duration {
        profile.add(&actuator.get("threaddump").await?);
        tokio::time::sleep(INTERVAL).await;
    }
    Ok(profile.report(start.elapsed()))
}

impl Profile {
    fn add(&mut self, dump: &Value) {
        self.dumps += 1;
        for thread in dump["threads"].as_array().into_iter().flatten() {
            let frames: Vec<&Value> = thread["stackTrace"]
                .as_array()
                .into_iter()
                .flatten()
                .collect();
            let Some(innermost) = frames.first() else {
                continue;
            };
            if frames.iter().any(|frame| takes_the_dump(frame)) {
                continue;
            }
            let own = frames.iter().find(|frame| is_own(frame));
            let spots = if thread["threadState"] == "RUNNABLE" && !waits(innermost) {
                &mut self.running
            } else if own.is_some() {
                &mut self.waiting
            } else {
                continue;
            };
            let place = own.unwrap_or(innermost);
            let spot = spots.entry(method(place)).or_default();
            spot.seen += 1;
            *spot.lines.entry(threaddump::location(place)).or_default() += 1;
            *spot.innermost.entry(method(innermost)).or_default() += 1;
        }
    }

    fn report(&self, elapsed: Duration) -> String {
        let mut lines = vec![format!(
            "{} thread dumps in {:.1} s",
            self.dumps,
            elapsed.as_secs_f64()
        )];
        lines.push(self.section("Running, average number of threads", &self.running));
        lines.push(self.section(
            "Waiting in application code (I/O, locks, sleep), average number of threads",
            &self.waiting,
        ));
        lines.join("\n")
    }

    fn section(&self, title: &str, spots: &HashMap<String, Spot>) -> String {
        if spots.is_empty() {
            return format!("{title}: none");
        }
        let mut sorted: Vec<(&String, &Spot)> = spots.iter().collect();
        sorted.sort_by(|left, right| {
            (right.1.seen.cmp(&left.1.seen)).then_with(|| left.0.cmp(right.0))
        });
        let average = |seen: usize| seen as f64 / self.dumps as f64;
        let total: usize = spots.values().map(|spot| spot.seen).sum();
        let mut lines = vec![format!("{title}: {:.1}", average(total))];
        for (name, spot) in sorted.iter().take(LIMIT) {
            let innermost = most_frequent(&spot.innermost);
            let mut line = format!("  {:.2} {}", average(spot.seen), most_frequent(&spot.lines));
            if innermost != name.as_str() {
                line.push_str(&format!(", mostly in {innermost}"));
            }
            lines.push(line);
        }
        if sorted.len() > LIMIT {
            lines.push(format!("  ... and {} more places", sorted.len() - LIMIT));
        }
        lines.join("\n")
    }
}

fn most_frequent(counts: &HashMap<String, usize>) -> &str {
    counts
        .iter()
        .max_by(|left, right| left.1.cmp(right.1).then_with(|| right.0.cmp(left.0)))
        .map_or("?", |(name, _)| name)
}

fn class(frame: &Value) -> &str {
    frame["className"].as_str().unwrap_or("?")
}

fn method(frame: &Value) -> String {
    format!(
        "{}.{}",
        class(frame),
        frame["methodName"].as_str().unwrap_or("?")
    )
}

/// Generated classes such as proxies are not own code either.
fn is_own(frame: &Value) -> bool {
    let class = class(frame);
    !class.contains("$$") && !LIBRARIES.iter().any(|library| class.starts_with(library))
}

fn takes_the_dump(frame: &Value) -> bool {
    class(frame).ends_with(".ThreadDumpEndpoint")
}

fn waits(innermost: &Value) -> bool {
    let method = innermost["methodName"].as_str().unwrap_or_default();
    innermost["nativeMethod"] == true && WAITING_CALLS.contains(&method)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn frame(class: &str, method: &str, line: i64, native: bool) -> Value {
        json!({ "className": class, "methodName": method, "fileName": "File.java", "lineNumber": line, "nativeMethod": native })
    }

    fn thread(state: &str, frames: &[Value]) -> Value {
        json!({ "threadState": state, "stackTrace": frames })
    }

    #[test]
    fn separates_work_from_waiting() {
        let render = |line| {
            thread(
                "RUNNABLE",
                &[
                    frame("java.util.regex.Pattern", "match", 7, false),
                    frame("com.example.Report$$SpringCGLIB$$0", "render", -1, false),
                    frame("com.example.Report", "render", line, false),
                    frame("org.springframework.web.Servlet", "service", 1, false),
                ],
            )
        };
        let query = thread(
            "RUNNABLE",
            &[
                frame("sun.nio.ch.Net", "poll", -2, true),
                frame("org.postgresql.Driver", "query", 5, false),
                frame("com.example.Orders", "find", 12, false),
            ],
        );
        let idle = thread(
            "WAITING",
            &[
                frame("jdk.internal.misc.Unsafe", "park", -2, true),
                frame("org.apache.tomcat.TaskQueue", "take", 3, false),
            ],
        );
        let selector = thread("RUNNABLE", &[frame("sun.nio.ch.KQueue", "poll", -2, true)]);
        let itself = thread(
            "RUNNABLE",
            &[
                frame("sun.management.ThreadImpl", "dumpThreads0", -2, true),
                frame(
                    "org.springframework.boot.actuate.management.ThreadDumpEndpoint",
                    "threadDump",
                    1,
                    false,
                ),
            ],
        );
        let mut profile = Profile::default();
        for line in [88, 88, 90] {
            profile.add(&json!({ "threads": [render(line), idle, selector, itself] }));
        }
        profile.add(&json!({ "threads": [query] }));
        assert_eq!(
            profile.report(Duration::from_secs(2)),
            "4 thread dumps in 2.0 s\n\
             Running, average number of threads: 0.8\n  \
             0.75 com.example.Report.render(File.java:88), mostly in java.util.regex.Pattern.match\n\
             Waiting in application code (I/O, locks, sleep), average number of threads: 0.2\n  \
             0.25 com.example.Orders.find(File.java:12), mostly in sun.nio.ch.Net.poll"
        );
    }

    #[test]
    fn says_when_nothing_happens() {
        let mut profile = Profile::default();
        profile.add(&json!({ "threads": [] }));
        assert!(
            profile
                .report(Duration::from_secs(1))
                .contains("Running, average number of threads: none")
        );
    }
}
