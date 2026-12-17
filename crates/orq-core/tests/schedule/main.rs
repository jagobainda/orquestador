use chrono::{DateTime, FixedOffset, MappedLocalTime, NaiveDate, NaiveDateTime, TimeZone, Utc};
use orq_core::schedule::{ScheduleError, resolve_target};

#[derive(Debug, Clone, Copy)]
struct TestMadrid;

const WINTER: i32 = 3600;
const SUMMER: i32 = 7200;

fn utc(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text).unwrap().to_utc()
}

impl TestMadrid {
    fn seconds(offset: i32) -> FixedOffset {
        FixedOffset::east_opt(offset).unwrap()
    }

    fn summer(instant: &NaiveDateTime) -> bool {
        let start = utc("2026-03-29T01:00:00Z").naive_utc();
        let end = utc("2026-10-25T01:00:00Z").naive_utc();
        (start..end).contains(instant)
    }
}

impl TimeZone for TestMadrid {
    type Offset = FixedOffset;

    fn from_offset(_offset: &FixedOffset) -> Self {
        Self
    }

    fn offset_from_local_date(&self, local: &NaiveDate) -> MappedLocalTime<FixedOffset> {
        self.offset_from_local_datetime(&local.and_hms_opt(12, 0, 0).unwrap())
    }

    fn offset_from_local_datetime(&self, local: &NaiveDateTime) -> MappedLocalTime<FixedOffset> {
        let valid: Vec<FixedOffset> = [SUMMER, WINTER]
            .into_iter()
            .map(Self::seconds)
            .filter(|offset| self.offset_from_utc_datetime(&(*local - *offset)) == *offset)
            .collect();
        match valid[..] {
            [] => MappedLocalTime::None,
            [single] => MappedLocalTime::Single(single),
            [earlier, later] => MappedLocalTime::Ambiguous(later, earlier),
            _ => unreachable!(),
        }
    }

    fn offset_from_utc_date(&self, utc: &NaiveDate) -> FixedOffset {
        self.offset_from_utc_datetime(&utc.and_hms_opt(12, 0, 0).unwrap())
    }

    fn offset_from_utc_datetime(&self, utc: &NaiveDateTime) -> FixedOffset {
        Self::seconds(if Self::summer(utc) { SUMMER } else { WINTER })
    }
}

fn target(value: &str, now: &str) -> Result<String, ScheduleError> {
    resolve_target(value, utc(now), &TestMadrid)
        .map(|instant| instant.to_rfc3339_opts(chrono::SecondsFormat::Secs, false))
}

#[test]
fn clock_time_is_today_while_still_ahead_and_tomorrow_otherwise() {
    let now = "2026-12-17T17:30:00Z";
    assert_eq!(target("19:00", now).unwrap(), "2026-12-17T18:00:00+00:00");
    assert_eq!(target("9:05", now).unwrap(), "2026-12-18T08:05:00+00:00");
    assert_eq!(target("18:30", now).unwrap(), "2026-12-18T17:30:00+00:00");
    assert_eq!(target("18:31", now).unwrap(), "2026-12-17T17:31:00+00:00");
}

#[test]
fn clock_time_crosses_the_month_and_the_year() {
    assert_eq!(
        target("00:15", "2026-12-31T22:30:00Z").unwrap(),
        "2026-12-31T23:15:00+00:00"
    );
    assert_eq!(
        target("00:15", "2026-12-31T23:45:00Z").unwrap(),
        "2027-01-01T23:15:00+00:00"
    );
    assert_eq!(
        target("03:00", "2026-11-30T22:00:00Z").unwrap(),
        "2026-12-01T02:00:00+00:00"
    );
}

#[test]
fn iso_without_zone_is_local_and_with_zone_is_exact() {
    let now = "2026-12-17T17:30:00Z";
    assert_eq!(
        target("2026-12-18T03:00", now).unwrap(),
        "2026-12-18T02:00:00+00:00"
    );
    assert_eq!(
        target("2026-12-18T03:00:30", now).unwrap(),
        "2026-12-18T02:00:30+00:00"
    );
    assert_eq!(
        target("2026-12-18T03:00Z", now).unwrap(),
        "2026-12-18T03:00:00+00:00"
    );
    assert_eq!(
        target("2026-12-18T03:00:10+05:30", now).unwrap(),
        "2026-12-17T21:30:10+00:00"
    );
    assert_eq!(
        target("2026-12-18T03:00-02:00", now).unwrap(),
        "2026-12-18T05:00:00+00:00"
    );
}

#[test]
fn rfc_3339_accepts_fractional_seconds() {
    let now = utc("2026-12-17T17:30:00Z");
    let exact = |value: &str| {
        resolve_target(value, now, &TestMadrid)
            .unwrap()
            .to_rfc3339_opts(chrono::SecondsFormat::Micros, true)
    };
    assert_eq!(
        exact("2026-12-18T03:00:00.5Z"),
        "2026-12-18T03:00:00.500000Z"
    );
    assert_eq!(
        exact("2026-12-18T03:00:00.123456+00:00"),
        "2026-12-18T03:00:00.123456Z"
    );
    assert_eq!(
        exact("2026-12-18T03:00:00.25-01:00"),
        "2026-12-18T04:00:00.250000Z"
    );
}

#[test]
fn local_instants_at_the_edges_of_the_calendar_do_not_overflow() {
    let now = utc("2026-12-17T17:30:00Z");
    let latest = NaiveDateTime::MAX.format("%Y-%m-%dT%H:%M").to_string();
    assert_eq!(latest, "+262142-12-31T23:59");
    let west = FixedOffset::west_opt(3600).unwrap();
    assert_eq!(
        resolve_target(&latest, now, &west),
        Err(ScheduleError::Invalid(latest.clone()))
    );
    let earliest = NaiveDateTime::MIN.format("%Y-%m-%dT%H:%M").to_string();
    let east = FixedOffset::east_opt(3600).unwrap();
    assert_eq!(
        resolve_target(&earliest, now, &east),
        Err(ScheduleError::Past(earliest.clone()))
    );
}

#[test]
fn spring_gap_moves_to_the_first_valid_minute_and_autumn_overlap_takes_the_first() {
    assert_eq!(
        target("02:30", "2026-03-28T23:00:00Z").unwrap(),
        "2026-03-29T01:00:00+00:00"
    );
    assert_eq!(
        target("2026-03-29T02:30:45", "2026-03-28T23:00:00Z").unwrap(),
        "2026-03-29T01:00:00+00:00"
    );
    assert_eq!(
        target("02:30", "2026-10-24T23:00:00Z").unwrap(),
        "2026-10-25T00:30:00+00:00"
    );
    assert_eq!(
        target("2026-10-25T02:30", "2026-10-24T23:00:00Z").unwrap(),
        "2026-10-25T00:30:00+00:00"
    );
}

#[test]
fn past_instants_and_waits_over_seven_days_are_rejected() {
    let now = "2026-12-17T17:30:00Z";
    assert_eq!(
        target("2026-12-17T18:30", now),
        Err(ScheduleError::Past("2026-12-17T18:30".into()))
    );
    assert_eq!(
        target("2026-12-17T17:30:00Z", now),
        Err(ScheduleError::Past("2026-12-17T17:30:00Z".into()))
    );
    assert_eq!(
        target("2026-12-24T17:30:00Z", now).unwrap(),
        "2026-12-24T17:30:00+00:00"
    );
    assert_eq!(
        target("2026-12-24T17:30:01Z", now),
        Err(ScheduleError::TooFar("2026-12-24T17:30:01Z".into()))
    );
}

#[test]
fn malformed_values_are_rejected_with_the_usage_hint() {
    for value in [
        "",
        "3",
        "24:00",
        "12:60",
        "12:5",
        "123:00",
        "a:00",
        "12:00:00",
        "mañana",
        "2026-12-18",
        "2026-12-18T25:00",
        "2026-02-30T10:00",
        "2026-12-18 03:00",
        "2026-12-18 03:00:00Z",
        "2026-12-18 03:00:00.5+00:00",
    ] {
        let error = target(value, "2026-12-17T17:30:00Z").unwrap_err();
        assert_eq!(error, ScheduleError::Invalid(value.into()), "{value}");
        assert_eq!(
            error.to_string(),
            format!("hora no válida: {value}; usa HH:MM o una fecha y hora ISO 8601")
        );
    }
    assert_eq!(
        ScheduleError::Past("x".into()).to_string(),
        "la hora x ya ha pasado"
    );
    assert_eq!(
        ScheduleError::TooFar("x".into()).to_string(),
        "la hora x está a más de 7 días"
    );
}
