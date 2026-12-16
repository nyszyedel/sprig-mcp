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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_iso_durations() {
        assert_eq!(millis("PT0.023S"), Some(23));
        assert_eq!(millis("PT1M2.5S"), Some(62_500));
        assert_eq!(millis("PT1H"), Some(3_600_000));
        assert_eq!(millis("P1D"), None);
    }
}
