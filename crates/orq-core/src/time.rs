use chrono::{DateTime, NaiveDateTime, ParseError, SecondsFormat, Utc};

pub fn utc_seconds(time: DateTime<Utc>) -> String {
    time.to_rfc3339_opts(SecondsFormat::Secs, false)
}

pub fn parse_utc_timestamp(text: &str) -> Result<DateTime<Utc>, ParseError> {
    let normalized = text.replace(' ', "T");
    DateTime::parse_from_rfc3339(&normalized)
        .map(|date| date.with_timezone(&Utc))
        .or_else(|_| {
            normalized
                .parse::<NaiveDateTime>()
                .map(|date| date.and_utc())
        })
}

#[cfg(test)]
mod tests {
    use chrono::DateTime;

    use super::{parse_utc_timestamp, utc_seconds};

    #[test]
    fn truncates_to_seconds_with_an_explicit_utc_offset() {
        let time = DateTime::from_timestamp(1_797_501_600, 987_654_321).unwrap();
        assert_eq!(utc_seconds(time), "2026-12-17T10:00:00+00:00");
    }

    #[test]
    fn parses_rfc3339_space_separated_and_naive_timestamps() {
        let expected = DateTime::from_timestamp(1_797_501_600, 0).unwrap();
        assert_eq!(
            parse_utc_timestamp("2026-12-17T10:00:00+00:00").unwrap(),
            expected
        );
        assert_eq!(
            parse_utc_timestamp("2026-12-17 11:00:00+01:00").unwrap(),
            expected
        );
        assert_eq!(
            parse_utc_timestamp("2026-12-17 10:00:00").unwrap(),
            expected
        );
        assert!(parse_utc_timestamp("").is_err());
        assert!(parse_utc_timestamp("invalida").is_err());
    }
}
