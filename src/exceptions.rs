use std::{
    collections::{HashMap, HashSet, VecDeque},
    iter,
};

use serde_json::Value;

use crate::profile;

const LIMIT: usize = 15;
const OLD_LIMIT: usize = 5;
const CALLERS: usize = 3;
const PROBLEMS: usize = 3;
/// How much of the end of the log to read.
pub const LOG_BYTES: usize = 2 * 1024 * 1024;
const MESSAGE_LENGTH: usize = 300;
/// How far a message may stretch over several lines between the exception and its first frame.
const MESSAGE_LINES: usize = 30;

/// An exception or one of its causes.
#[derive(Default)]
struct Cause {
    class: String,
    message: String,
    frames: Vec<String>,
}

/// One logged stack trace, from the exception to its root cause.
struct Trace {
    event: String,
    causes: Vec<Cause>,
}

struct Group {
    count: usize,
    last: Trace,
}

/// The stack traces in a log, those with the same root cause and place in the code counted as one.
pub fn summarize(log: &str, query: Option<&str>) -> String {
    let needle = query.unwrap_or_default().to_lowercase();
    let lines: Vec<String> = log.lines().flat_map(expand).collect();
    let start = lines.iter().rposition(|line| is_start(line));
    let (old, current) = lines.split_at(start.unwrap_or_default());
    let current = Group::all(current, &needle);
    let mut old = Group::all(old, &needle);
    old.retain(|group| {
        current
            .iter()
            .all(|other| other.last.key() != group.last.key())
    });
    if current.is_empty() && old.is_empty() {
        return match query {
            Some(query) => format!("No stack trace at the end of the log contains '{query}'."),
            None => "No stack traces at the end of the log.".to_owned(),
        };
    }
    let since = match start {
        Some(_) => "since the last start of the application",
        None => "at the end of the log",
    };
    let mut lines = Vec::new();
    if current.is_empty() {
        lines.push(format!("No such exceptions {since}."));
    } else {
        lines.push(format!("Exceptions {since}, the most frequent first:"));
        lines.extend(list(&current, LIMIT));
    }
    if !old.is_empty() {
        lines.push("Only before the last start, maybe fixed since:".to_owned());
        lines.extend(list(&old, OLD_LIMIT));
    }
    lines.join("\n")
}

/// The most frequent exceptions since the last start with the query in their trace, each in one line.
pub fn problems(log: &str, query: &str) -> Vec<String> {
    let lines: Vec<String> = log.lines().flat_map(expand).collect();
    let start = lines.iter().rposition(|line| is_start(line));
    let groups = Group::all(&lines[start.unwrap_or_default()..], &query.to_lowercase());
    let mut problems: Vec<String> = groups
        .iter()
        .take(PROBLEMS)
        .map(|group| {
            let trace = &group.last;
            format!(
                "{}x {} at {}",
                group.count,
                trace.root().describe(),
                trace.place()
            )
        })
        .collect();
    if groups.len() > PROBLEMS {
        problems.push(format!(
            "{} more exceptions, see exceptions",
            groups.len() - PROBLEMS
        ));
    }
    problems
}

fn list(groups: &[Group], limit: usize) -> Vec<String> {
    let mut lines: Vec<String> = groups.iter().take(limit).map(Group::describe).collect();
    if groups.len() > limit {
        lines.push(format!(
            "... and {} more. Use a query.",
            groups.len() - limit
        ));
    }
    lines
}

/// The first line Spring Boot logs, e.g. "Starting ShopApplication v1.0 using Java 25 with PID 42".
fn is_start(line: &str) -> bool {
    ["Starting ", " using Java ", " with PID "]
        .iter()
        .all(|part| line.contains(part))
}

impl Group {
    /// The most frequent group first.
    fn all(lines: &[String], needle: &str) -> Vec<Self> {
        let mut groups: HashMap<(String, String), Self> = HashMap::new();
        for trace in traces(lines).filter(|trace| trace.contains(needle)) {
            let (class, place) = trace.key();
            let key = (class.to_owned(), place.to_owned());
            let count = groups.get(&key).map_or(0, |group| group.count) + 1;
            groups.insert(key, Self { count, last: trace });
        }
        let mut groups: Vec<Self> = groups.into_values().collect();
        groups.sort_by(|left, right| {
            (right.count.cmp(&left.count)).then_with(|| left.last.key().cmp(&right.last.key()))
        });
        groups
    }

    fn describe(&self) -> String {
        let trace = &self.last;
        let root = trace.root();
        let mut lines = vec![format!("{}x {}", self.count, root.describe())];
        lines.push(format!("  at {}", trace.place()));
        let callers = trace.callers();
        if !callers.is_empty() {
            lines.push(format!("  called by {}", callers.join(" < ")));
        }
        let outer: Vec<&str> = trace.causes[..trace.causes.len() - 1]
            .iter()
            .map(|cause| cause.class.as_str())
            .collect();
        if !outer.is_empty() {
            lines.push(format!("  wrapped in {}", outer.join(" > ")));
        }
        if !trace.event.is_empty() {
            lines.push(format!("  last: {}", shorten(&trace.event)));
        }
        lines.join("\n")
    }
}

impl Trace {
    /// What makes two traces the same problem.
    fn key(&self) -> (&str, &str) {
        (&self.root().class, self.place())
    }

    fn root(&self) -> &Cause {
        self.causes.last().expect("a trace has at least one cause")
    }

    /// The innermost frame in the code of the application, otherwise the innermost frame at all.
    fn place(&self) -> &str {
        self.causes
            .iter()
            .rev()
            .flat_map(|cause| &cause.frames)
            .find(|frame| is_own(frame))
            .or(self.root().frames.first())
            .map_or("?", String::as_str)
    }

    /// The methods of the application that led to the place, the closest first.
    fn callers(&self) -> Vec<&str> {
        let mut methods = HashSet::new();
        self.causes
            .iter()
            .rev()
            .flat_map(|cause| &cause.frames)
            .filter(|frame| is_own(frame) && methods.insert(frame.split('(').next()))
            .skip(1)
            .take(CALLERS)
            .map(String::as_str)
            .collect()
    }

    fn contains(&self, needle: &str) -> bool {
        iter::once(&self.event)
            .chain(self.causes.iter().flat_map(|cause| {
                [&cause.class, &cause.message]
                    .into_iter()
                    .chain(&cause.frames)
            }))
            .any(|text| text.to_lowercase().contains(needle))
    }
}

impl Cause {
    fn describe(&self) -> String {
        if self.message.is_empty() {
            self.class.clone()
        } else {
            format!("{}: {}", self.class, shorten(&self.message))
        }
    }

    /// Reads "com.example.OrderException: message".
    fn parse(line: &str) -> Option<Self> {
        let line = match line.strip_prefix("Exception in thread \"") {
            Some(rest) => rest.split_once("\" ")?.1,
            None => line,
        };
        let (class, message) = line.split_once(": ").unwrap_or((line, ""));
        let class = class.trim_end_matches(':').trim_end();
        let qualified = class.contains('.')
            && class.split('.').all(|part| {
                part.starts_with(|first: char| first.is_alphabetic() || first == '_')
                    && part
                        .chars()
                        .all(|char| char.is_alphanumeric() || char == '_' || char == '$')
            });
        qualified.then(|| Self {
            class: class.to_owned(),
            message: message.trim().to_owned(),
            frames: Vec::new(),
        })
    }
}

fn traces(lines: &[String]) -> impl Iterator<Item = Trace> {
    let mut position = 0;
    iter::from_fn(move || {
        while position < lines.len() {
            if frame(&lines[position]).is_none() {
                position += 1;
                continue;
            }
            let first_frame = position;
            while position < lines.len() && belongs_to_trace(lines, position) {
                position += 1;
            }
            if let Some(trace) = read(lines, first_frame, position) {
                return Some(trace);
            }
        }
        None
    })
}

/// Structured logs have the whole stack trace in one field.
fn expand(line: &str) -> VecDeque<String> {
    let json = line
        .starts_with('{')
        .then(|| serde_json::from_str::<Value>(line).ok())
        .flatten();
    let Some(json) = json else {
        return VecDeque::from([line.to_owned()]);
    };
    let text = |pointers: &[&str]| match pointers.iter().find_map(|pointer| json.pointer(pointer)) {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Number(seconds)) => seconds.to_string(),
        _ => String::new(),
    };
    let trace = text(&[
        "/error/stack_trace",
        "/error.stack_trace",
        "/stack_trace",
        "/_error_stack_trace",
    ]);
    let event = format!(
        "{} {}",
        text(&["/@timestamp", "/timestamp"]),
        text(&["/message", "/short_message"]).replace('\n', " ")
    );
    let mut lines: VecDeque<String> = trace.lines().map(str::to_owned).collect();
    lines.push_front(event.trim().to_owned());
    lines
}

/// Whether the line continues the stack trace before it. The message of a cause may have several lines.
fn belongs_to_trace(lines: &[String], position: usize) -> bool {
    let line = &lines[position];
    if continues(line) {
        return true;
    }
    lines[..position]
        .iter()
        .rev()
        .take(MESSAGE_LINES)
        .take_while(|line| frame(line).is_none())
        .any(|line| line.trim_start().starts_with("Caused by: "))
        && lines[position..]
            .iter()
            .take(MESSAGE_LINES)
            .any(|line| frame(line).is_some())
}

fn continues(line: &str) -> bool {
    let text = line.trim_start();
    frame(line).is_some()
        || text.starts_with("Caused by: ")
        || text.starts_with("Suppressed: ")
        || text.starts_with("... ")
}

fn read(lines: &[String], first_frame: usize, end: usize) -> Option<Trace> {
    let earliest = first_frame.saturating_sub(MESSAGE_LINES);
    let (header, exception) = (earliest..first_frame)
        .rev()
        .take_while(|&position| !continues(&lines[position]))
        .find_map(|position| Some((position, Cause::parse(&lines[position])?)))?;
    let event = lines[..header]
        .iter()
        .rev()
        .take(2)
        .find(|line| !line.trim().is_empty())
        .filter(|line| !continues(line))
        .cloned()
        .unwrap_or_default();
    let mut causes = vec![exception];
    let mut suppressed = false;
    for line in &lines[first_frame..end] {
        if let Some(cause) = line.strip_prefix("Caused by: ") {
            suppressed = false;
            causes.extend(Cause::parse(cause));
        } else if line.trim_start().starts_with("Suppressed: ") {
            suppressed = true;
        } else if let (false, Some(frame), Some(cause)) =
            (suppressed, frame(line), causes.last_mut())
        {
            cause.frames.push(frame.to_owned());
        }
    }
    Some(Trace { event, causes })
}

/// Reads "at app//com.example.Orders.find(Orders.java:12) ~[orders.jar:1.0]" without class loader and jar.
fn frame(line: &str) -> Option<&str> {
    let frame = line
        .strip_prefix(char::is_whitespace)?
        .trim_start()
        .strip_prefix("at ")?;
    let (method, _) = frame.split_once('(')?;
    let end = frame.find(')')? + 1;
    let start = method.rfind('/').map_or(0, |slash| slash + 1);
    Some(&frame[start..end])
}

fn is_own(frame: &str) -> bool {
    let method = frame.split('(').next().unwrap_or_default();
    method
        .rsplit_once('.')
        .is_some_and(|(class, _)| profile::is_own(class))
}

fn shorten(text: &str) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() <= MESSAGE_LENGTH {
        return text;
    }
    text.chars().take(MESSAGE_LENGTH).collect::<String>() + "..."
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOG: &str = "\tat com.example.Cut.off(Cut.java:1)
2026-12-25T09:00:00 ERROR [main] Servlet.service() threw exception

jakarta.servlet.ServletException: Request processing failed
\tat org.springframework.web.servlet.FrameworkServlet.doGet(FrameworkServlet.java:900) ~[spring-webmvc.jar:7]
\tat com.example.Filter.doFilter(Filter.java:20)
\tSuppressed: java.io.IOException: closed
\t\tat com.example.Pool.close(Pool.java:5)
Caused by: java.lang.IllegalStateException: no stock
for order 7
\tat java.base/java.util.Optional.orElseThrow(Optional.java:403)
\tat app//com.example.Orders$$SpringCGLIB$$0.find(<generated>)
\tat app//com.example.Orders.find(Orders.java:12) ~[classes/:na]
\t... 40 common frames omitted
2026-12-25T09:00:01 INFO [main] fine
2026-12-25T09:00:02 ERROR [jobs] Unexpected error occurred in scheduled task
java.net.ConnectException
\tat java.base/sun.nio.ch.Net.connect(Net.java:1)
2026-12-25T09:00:03 ERROR [jobs] Unexpected error occurred in scheduled task
java.net.ConnectException
\tat java.base/sun.nio.ch.Net.connect(Net.java:1)
";

    #[test]
    fn counts_exceptions_by_root_cause_and_place() {
        assert_eq!(
            summarize(LOG, None),
            "Exceptions at the end of the log, the most frequent first:
2x java.net.ConnectException
  at sun.nio.ch.Net.connect(Net.java:1)
  last: 2026-12-25T09:00:03 ERROR [jobs] Unexpected error occurred in scheduled task
1x java.lang.IllegalStateException: no stock
  at com.example.Orders.find(Orders.java:12)
  called by com.example.Filter.doFilter(Filter.java:20)
  wrapped in jakarta.servlet.ServletException
  last: 2026-12-25T09:00:00 ERROR [main] Servlet.service() threw exception"
        );
    }

    #[test]
    fn shows_the_methods_that_led_to_the_exception() {
        let log = "ERROR failed
com.example.ApiException: failed
\tat com.example.Api.get(Api.java:9)
\tat org.springframework.web.Servlet.doGet(Servlet.java:3)
Caused by: com.example.StockException: empty
\tat com.example.Stock.take(Stock.java:5)
\tat com.example.Orders$$SpringCGLIB$$0.find(<generated>)
\tat com.example.Orders.find(Orders.java:7)
\tat com.example.Api.get(Api.java:8)
\t... 1 common frames omitted
";
        assert!(
            summarize(log, None).contains(
                "\n  at com.example.Stock.take(Stock.java:5)\n  called by com.example.Orders.find(Orders.java:7) < com.example.Api.get(Api.java:8)\n"
            ),
            "{}",
            summarize(log, None)
        );
    }

    #[test]
    fn separates_exceptions_before_the_last_start() {
        let start =
            "INFO 42 --- [main] demo.App : Starting App v1.0 using Java 25 with PID 42 (app.jar)\n";
        let trace = |line| {
            format!(
                "ERROR failed\ncom.example.OrderException\n\tat com.example.Orders.find(Orders.java:{line})\n"
            )
        };
        let log = [start, &trace(1), &trace(2), &trace(2), start, &trace(2)].concat();
        let summary = summarize(&log, None);
        assert_eq!(
            summary,
            "Exceptions since the last start of the application, the most frequent first:
1x com.example.OrderException
  at com.example.Orders.find(Orders.java:2)
  last: ERROR failed
Only before the last start, maybe fixed since:
1x com.example.OrderException
  at com.example.Orders.find(Orders.java:1)
  last: ERROR failed"
        );
        assert_eq!(
            problems(&log, "Orders.find("),
            ["1x com.example.OrderException at com.example.Orders.find(Orders.java:2)"]
        );
        let restarted = summarize(&(log + start), None);
        assert!(
            restarted.starts_with("No such exceptions since the last start"),
            "{restarted}"
        );
    }

    #[test]
    fn filters_by_any_part_of_the_trace() {
        let orders = summarize(LOG, Some("orders.java"));
        assert!(orders.contains("no stock") && !orders.contains("ConnectException"));
        assert_eq!(
            summarize(LOG, Some("Timeout")),
            "No stack trace at the end of the log contains 'Timeout'."
        );
        assert_eq!(
            summarize("INFO all good\n", None),
            "No stack traces at the end of the log."
        );
    }

    #[test]
    fn finds_the_exception_above_a_message_of_several_lines() {
        let log = "09:00 ERROR failed\norg.example.BadSqlException: \n### Error: syntax\n### SQL: select 1\n\tat com.example.Repository.find(Repository.java:8)\n";
        let summary = summarize(log, None);
        assert!(
            summary.contains("1x org.example.BadSqlException\n"),
            "{summary}"
        );
        assert!(summary.contains("last: 09:00 ERROR failed"), "{summary}");
    }

    #[test]
    fn reads_structured_logs() {
        let trace =
            "java.lang.IllegalStateException: no rate\n\tat com.example.Rates.find(Rates.java:3)\n";
        let ecs = serde_json::json!({
            "@timestamp": "2026-12-25T09:00:00Z", "message": "Payment failed", "error": { "stack_trace": trace }
        });
        let logstash = serde_json::json!({
            "@timestamp": "2026-12-25T09:01:00Z", "message": "Payment failed", "stack_trace": trace
        });
        let gelf = serde_json::json!({
            "timestamp": 1798189064.996, "short_message": "Payment failed", "_error_stack_trace": trace
        });
        assert!(
            summarize(&gelf.to_string(), None).ends_with("last: 1798189064.996 Payment failed")
        );
        let summary = summarize(
            &format!("{ecs}\n{{\"message\":\"fine\"}}\n{logstash}\n"),
            None,
        );
        assert!(
            summary.contains("2x java.lang.IllegalStateException: no rate"),
            "{summary}"
        );
        assert!(
            summary.ends_with("last: 2026-12-25T09:01:00Z Payment failed"),
            "{summary}"
        );
    }
}
