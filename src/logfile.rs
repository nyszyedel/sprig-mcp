const DEFAULT_LINES: usize = 100;
const MAX_LINES: usize = 500;

pub fn summarize(log: &str, lines: Option<usize>) -> String {
    let limit = lines.unwrap_or(DEFAULT_LINES).clamp(1, MAX_LINES);
    let all: Vec<&str> = log.lines().collect();
    if all.is_empty() {
        return "The log file is empty.".to_owned();
    }
    all[all.len().saturating_sub(limit)..].join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOG: &str = "INFO Started OrdersApplication\nERROR Payment failed\njava.lang.IllegalStateException: no rate\nINFO Order 7 created\n";

    #[test]
    fn shows_the_last_lines() {
        assert_eq!(
            summarize(LOG, Some(2)),
            "java.lang.IllegalStateException: no rate\nINFO Order 7 created"
        );
        assert_eq!(summarize(LOG, None), LOG.trim_end());
        assert_eq!(summarize("", None), "The log file is empty.");
    }
}
