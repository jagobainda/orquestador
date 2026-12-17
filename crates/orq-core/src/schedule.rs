use chrono::{
    DateTime, Duration, FixedOffset, LocalResult, NaiveDate, NaiveDateTime, NaiveTime, TimeZone,
    Timelike, Utc,
};

pub const MAX_WAIT_SECONDS: i64 = 604_800;

const LOCAL_FORMATS: [&str; 2] = ["%Y-%m-%dT%H:%M:%S", "%Y-%m-%dT%H:%M"];
const MINUTE_UTC_FORMAT: &str = "%Y-%m-%dT%H:%MZ";
const MINUTE_OFFSET_FORMAT: &str = "%Y-%m-%dT%H:%M%:z";
const RFC_3339_SEPARATOR: usize = "YYYY-MM-DD".len();
const GAP_SEARCH_MINUTES: i64 = 48 * 60;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ScheduleError {
    #[error("hora no válida: {0}; usa HH:MM o una fecha y hora ISO 8601")]
    Invalid(String),
    #[error("la hora {0} ya ha pasado")]
    Past(String),
    #[error("la hora {0} está a más de 7 días")]
    TooFar(String),
}

pub fn resolve_target<Tz: TimeZone>(
    value: &str,
    now: DateTime<Utc>,
    zone: &Tz,
) -> Result<DateTime<Utc>, ScheduleError> {
    let invalid = || ScheduleError::Invalid(value.to_owned());
    let target = match clock_time(value) {
        Some(time) => next_occurrence(time, now, zone).ok_or_else(invalid)?,
        None => instant(value, zone).ok_or_else(invalid)?,
    };
    if target <= now {
        return Err(ScheduleError::Past(value.to_owned()));
    }
    if target - now > Duration::seconds(MAX_WAIT_SECONDS) {
        return Err(ScheduleError::TooFar(value.to_owned()));
    }
    Ok(target)
}

fn clock_time(value: &str) -> Option<NaiveTime> {
    let (hour, minute) = value.split_once(':')?;
    let digits = |text: &str, lengths: &[usize]| {
        (lengths.contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_digit()))
            .then(|| text.parse::<u32>().ok())
            .flatten()
    };
    NaiveTime::from_hms_opt(digits(hour, &[1, 2])?, digits(minute, &[2])?, 0)
}

fn next_occurrence<Tz: TimeZone>(
    time: NaiveTime,
    now: DateTime<Utc>,
    zone: &Tz,
) -> Option<DateTime<Utc>> {
    let today = zone.from_utc_datetime(&now.naive_utc()).date_naive();
    let at = |date: NaiveDate| local_instant(date.and_time(time), zone);
    let candidate = at(today)?;
    if candidate > now {
        Some(candidate)
    } else {
        at(today.succ_opt()?)
    }
}

fn instant<Tz: TimeZone>(value: &str, zone: &Tz) -> Option<DateTime<Utc>> {
    if let Some(local) = LOCAL_FORMATS
        .into_iter()
        .find_map(|format| NaiveDateTime::parse_from_str(value, format).ok())
    {
        return local_instant(local, zone);
    }
    if value.as_bytes().get(RFC_3339_SEPARATOR) != Some(&b'T') {
        return None;
    }
    if let Ok(utc) = NaiveDateTime::parse_from_str(value, MINUTE_UTC_FORMAT) {
        return Some(utc.and_utc());
    }
    DateTime::parse_from_rfc3339(value)
        .or_else(|_| DateTime::<FixedOffset>::parse_from_str(value, MINUTE_OFFSET_FORMAT))
        .ok()
        .map(|instant| instant.with_timezone(&Utc))
}

fn local_instant<Tz: TimeZone>(local: NaiveDateTime, zone: &Tz) -> Option<DateTime<Utc>> {
    earliest_instant(local, zone).or_else(|| {
        let minute = local.with_second(0)?.with_nanosecond(0)?;
        (1..=GAP_SEARCH_MINUTES).find_map(|minutes| {
            earliest_instant(minute.checked_add_signed(Duration::minutes(minutes))?, zone)
        })
    })
}

fn earliest_instant<Tz: TimeZone>(local: NaiveDateTime, zone: &Tz) -> Option<DateTime<Utc>> {
    match zone.from_local_datetime(&local) {
        LocalResult::Single(instant) => Some(instant.with_timezone(&Utc)),
        LocalResult::Ambiguous(first, second) => {
            Some(first.with_timezone(&Utc).min(second.with_timezone(&Utc)))
        }
        LocalResult::None => None,
    }
}
