use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde_json::Value;

const SHOWN_PER_LOCK: usize = 5;

pub fn summarize(dump: &Value) -> String {
    let threads: Vec<&Value> = dump["threads"].as_array().into_iter().flatten().collect();
    let mut lines = vec![states(&threads)];
    lines.extend(deadlocks(&threads));
    let mut by_lock: BTreeMap<String, Vec<&Value>> = BTreeMap::new();
    for thread in threads.iter().filter(|thread| stuck(thread)) {
        let lock = thread["lockName"].as_str().unwrap_or("no lock").to_owned();
        by_lock.entry(lock).or_default().push(thread);
    }
    let mut groups: Vec<(String, Vec<&Value>)> = by_lock.into_iter().collect();
    groups.sort_by_key(|(_, waiting)| std::cmp::Reverse(waiting.len()));
    for (lock, waiting) in groups {
        let mut header = format!("{} waiting for {lock}", waiting.len());
        if let Some(owner) = waiting[0]["lockOwnerName"]
            .as_str()
            .filter(|owner| !owner.is_empty())
        {
            header.push_str(&format!(", held by {owner}"));
        }
        lines.push(header);
        for thread in waiting.iter().take(SHOWN_PER_LOCK) {
            lines.push(format!(
                "  {} [{}] at {}",
                thread["threadName"].as_str().unwrap_or("?"),
                thread["threadState"].as_str().unwrap_or("?"),
                frame(thread)
            ));
        }
        if waiting.len() > SHOWN_PER_LOCK {
            lines.push(format!("  ... and {} more", waiting.len() - SHOWN_PER_LOCK));
        }
    }
    lines.join("\n")
}

/// Thread id and lock of every blocked thread.
pub fn blocked(dump: &Value) -> HashSet<(i64, &str)> {
    dump["threads"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|thread| thread["threadState"] == "BLOCKED")
        .filter_map(|thread| Some((thread["threadId"].as_i64()?, thread["lockName"].as_str()?)))
        .collect()
}

fn deadlocks(threads: &[&Value]) -> Vec<String> {
    let by_id: HashMap<i64, &Value> = threads
        .iter()
        .filter_map(|thread| Some((thread["threadId"].as_i64()?, *thread)))
        .collect();
    let owner = |id: i64| {
        by_id
            .get(&id)
            .and_then(|thread| thread["lockOwnerId"].as_i64())
            .filter(|owner| *owner >= 0)
    };
    let mut cycles: BTreeSet<Vec<i64>> = BTreeSet::new();
    for &start in by_id.keys() {
        let mut cycle = vec![start];
        let mut current = start;
        while let Some(next) = owner(current) {
            if next == start {
                let lowest = cycle.iter().min().copied().unwrap_or(start);
                let first = cycle.iter().position(|id| *id == lowest);
                cycle.rotate_left(first.unwrap_or_default());
                cycles.insert(cycle);
                break;
            }
            if cycle.contains(&next) {
                break;
            }
            cycle.push(next);
            current = next;
        }
    }
    cycles
        .iter()
        .map(|cycle| {
            let steps: Vec<String> = cycle
                .iter()
                .map(|id| {
                    let thread = by_id[id];
                    format!(
                        "{} waits for {} held by {}",
                        thread["threadName"].as_str().unwrap_or("?"),
                        thread["lockName"].as_str().unwrap_or("a lock"),
                        thread["lockOwnerName"].as_str().unwrap_or("?")
                    )
                })
                .collect();
            format!("DEADLOCK: {}", steps.join(", "))
        })
        .collect()
}

fn stuck(thread: &Value) -> bool {
    matches!(thread["threadState"].as_str(), Some("BLOCKED" | "WAITING"))
}

fn states(threads: &[&Value]) -> String {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for thread in threads {
        *counts
            .entry(thread["threadState"].as_str().unwrap_or("UNKNOWN"))
            .or_default() += 1;
    }
    let counts: Vec<String> = counts
        .iter()
        .map(|(state, count)| format!("{count} {state}"))
        .collect();
    format!("{} threads: {}", threads.len(), counts.join(", "))
}

fn frame(thread: &Value) -> String {
    let frames: Vec<&Value> = thread["stackTrace"]
        .as_array()
        .into_iter()
        .flatten()
        .collect();
    let Some(frame) = frames
        .iter()
        .find(|frame| !jdk(frame["className"].as_str().unwrap_or_default()))
        .or(frames.first())
    else {
        return "unknown location".to_owned();
    };
    location(frame)
}

/// Class, method and line of a stack frame.
pub fn location(frame: &Value) -> String {
    let class = frame["className"].as_str().unwrap_or("?");
    let method = frame["methodName"].as_str().unwrap_or("?");
    match (frame["fileName"].as_str(), frame["lineNumber"].as_i64()) {
        (Some(file), Some(line)) if line > 0 => format!("{class}.{method}({file}:{line})"),
        _ => format!("{class}.{method}"),
    }
}

fn jdk(class: &str) -> bool {
    ["java.", "javax.", "jdk.", "sun."]
        .iter()
        .any(|prefix| class.starts_with(prefix))
}

/// Deadlocks and threads that are blocked by the same lock in two dumps taken one after the other.
pub fn problems(first: &Value, second: &Value) -> Vec<String> {
    let threads: Vec<&Value> = second["threads"].as_array().into_iter().flatten().collect();
    let mut found = deadlocks(&threads);
    let blocked = blocked(first).intersection(&blocked(second)).count();
    if blocked > 0 && found.is_empty() {
        found.push(format!(
            "{blocked} blocked, see thread_dump for the lock they wait for"
        ));
    }
    found
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn thread(
        name: &str,
        id: i64,
        state: &str,
        lock: Option<&str>,
        owner: Option<(i64, &str)>,
    ) -> Value {
        let mut thread = json!({
            "threadName": name,
            "threadId": id,
            "threadState": state,
            "lockName": lock,
            "lockOwnerId": -1,
            "stackTrace": [
                { "className": "jdk.internal.misc.Unsafe", "methodName": "park", "nativeMethod": true, "lineNumber": -2 },
                { "className": "com.example.OrderService", "methodName": "reserve", "fileName": "OrderService.java", "lineNumber": 42 }
            ]
        });
        if let Some((owner_id, owner)) = owner {
            thread["lockOwnerId"] = json!(owner_id);
            thread["lockOwnerName"] = json!(owner);
        }
        thread
    }

    #[test]
    fn groups_blocked_and_waiting_threads_by_lock() {
        let monitor = Some("java.lang.Object@1a2b");
        let condition =
            Some("java.util.concurrent.locks.AbstractQueuedSynchronizer$ConditionObject@3c4d");
        let dump = json!({ "threads": [
            thread("main", 1, "RUNNABLE", None, None),
            thread("http-nio-8080-exec-1", 31, "BLOCKED", monitor, Some((30, "scheduling-1"))),
            thread("http-nio-8080-exec-2", 32, "BLOCKED", monitor, Some((30, "scheduling-1"))),
            thread("scheduling-1", 30, "TIMED_WAITING", None, None),
            thread("pool-1-thread-1", 40, "WAITING", condition, None),
        ]});
        assert_eq!(
            summarize(&dump),
            "5 threads: 2 BLOCKED, 1 RUNNABLE, 1 TIMED_WAITING, 1 WAITING\n\
             2 waiting for java.lang.Object@1a2b, held by scheduling-1\n  \
             http-nio-8080-exec-1 [BLOCKED] at com.example.OrderService.reserve(OrderService.java:42)\n  \
             http-nio-8080-exec-2 [BLOCKED] at com.example.OrderService.reserve(OrderService.java:42)\n\
             1 waiting for java.util.concurrent.locks.AbstractQueuedSynchronizer$ConditionObject@3c4d\n  \
             pool-1-thread-1 [WAITING] at com.example.OrderService.reserve(OrderService.java:42)"
        );
    }

    #[test]
    fn points_out_deadlocks() {
        let dump = json!({ "threads": [
            thread("orders", 11, "BLOCKED", Some("java.lang.Object@aa"), Some((12, "payments"))),
            thread("payments", 12, "BLOCKED", Some("java.lang.Object@bb"), Some((11, "orders"))),
            thread("http-nio-8080-exec-1", 13, "BLOCKED", Some("java.lang.Object@bb"), Some((11, "orders"))),
        ]});
        let summary = summarize(&dump);
        assert_eq!(
            summary.lines().nth(1).unwrap(),
            "DEADLOCK: orders waits for java.lang.Object@aa held by payments, payments waits for java.lang.Object@bb held by orders"
        );
        assert_eq!(summary.matches("DEADLOCK").count(), 1);
    }

    #[test]
    fn shortens_long_groups() {
        let threads: Vec<Value> = (1..=7)
            .map(|id| {
                thread(
                    &format!("worker-{id}"),
                    id,
                    "WAITING",
                    Some("queue@1"),
                    None,
                )
            })
            .collect();
        let summary = summarize(&json!({ "threads": threads }));
        assert!(summary.contains("\n7 waiting for queue@1\n"));
        assert!(summary.ends_with("worker-5 [WAITING] at com.example.OrderService.reserve(OrderService.java:42)\n  ... and 2 more"));
    }

    #[test]
    fn ignores_threads_that_were_blocked_only_for_a_moment() {
        let dump = |lock: &str| {
            json!({ "threads": [
                { "threadId": 1, "threadState": "BLOCKED", "lockName": lock, "lockOwnerId": -1 }
            ] })
        };
        assert!(problems(&dump("a"), &dump("b")).is_empty());
        assert_eq!(
            problems(&dump("a"), &dump("a")),
            ["1 blocked, see thread_dump for the lock they wait for"]
        );
    }
}
