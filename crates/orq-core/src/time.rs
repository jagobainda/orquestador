use chrono::{DateTime, SecondsFormat, Utc};

pub fn utc_seconds(time: DateTime<Utc>) -> String {
    time.to_rfc3339_opts(SecondsFormat::Secs, false)
}

#[cfg(test)]
mod tests {
    use chrono::DateTime;

    use super::utc_seconds;

    #[test]
    fn truncates_to_seconds_with_an_explicit_utc_offset() {
        let time = DateTime::from_timestamp(1_797_501_600, 987_654_321).unwrap();
        assert_eq!(utc_seconds(time), "2026-12-17T10:00:00+00:00");
    }
}
