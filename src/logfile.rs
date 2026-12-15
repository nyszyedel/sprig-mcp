const DEFAULT_LINES: usize = 100;
const MAX_LINES: usize = 500;

pub fn summarize(log: &str, filter: Option<&str>, lines: Option<usize>) -> String {
    let limit = lines.unwrap_or(DEFAULT_LINES).clamp(1, MAX_LINES);
    if log.is_empty() {
        return "The log file is empty.".to_owned();
    }
    let needle = filter.unwrap_or_default().to_lowercase();
    let matching: Vec<&str> = log
        .lines()
        .filter(|line| line.to_lowercase().contains(&needle))
        .collect();
    match filter {
        Some(filter) if matching.is_empty() => {
            format!("No line at the end of the log file contains '{filter}'.")
        }
        _ => matching[matching.len().saturating_sub(limit)..].join("\n"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOG: &str = "INFO Started OrdersApplication\nERROR Payment failed\njava.lang.IllegalStateException: no rate\nINFO Order 7 created\n";

    #[test]
    fn shows_the_last_lines() {
        assert_eq!(
            summarize(LOG, None, Some(2)),
            "java.lang.IllegalStateException: no rate\nINFO Order 7 created"
        );
        assert_eq!(summarize(LOG, None, None), LOG.trim_end());
        assert_eq!(summarize("", None, None), "The log file is empty.");
    }

    #[test]
    fn filters_lines_ignoring_case() {
        assert_eq!(summarize(LOG, Some("error"), None), "ERROR Payment failed");
        assert_eq!(
            summarize(LOG, Some("timeout"), None),
            "No line at the end of the log file contains 'timeout'."
        );
    }
}
