/// Milliseconds of an ISO 8601 duration as Java prints it, e.g. PT1M2.5S.
pub fn millis(duration: &str) -> Option<u64> {
    let mut rest = duration.strip_prefix("PT")?;
    let mut seconds = 0.0;
    for (unit, factor) in [('H', 3600.0), ('M', 60.0), ('S', 1.0)] {
        if let Some((value, tail)) = rest.split_once(unit) {
            seconds += value.parse::<f64>().ok()? * factor;
            rest = tail;
        }
    }
    rest.is_empty().then(|| (seconds * 1000.0).round() as u64)
}

/// A short text for a time in seconds, e.g. 23 ms or 1.5 s.
pub fn of_seconds(seconds: f64) -> String {
    match seconds {
        seconds if seconds < 0.001 => "less than 1 ms".to_owned(),
        seconds if seconds < 1.0 => format!("{:.0} ms", seconds * 1000.0),
        seconds => format!("{seconds:.1} s"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortens_seconds() {
        assert_eq!(of_seconds(0.0002), "less than 1 ms");
        assert_eq!(of_seconds(0.023), "23 ms");
        assert_eq!(of_seconds(1.52), "1.5 s");
    }

    #[test]
    fn converts_iso_durations() {
        assert_eq!(millis("PT0.023S"), Some(23));
        assert_eq!(millis("PT1M2.5S"), Some(62_500));
        assert_eq!(millis("PT1H"), Some(3_600_000));
        assert_eq!(millis("P1D"), None);
    }
}
