use std::thread;
use std::time::Duration;

use chrono::{DateTime, Local, Utc};
use orq_core::schedule::{ScheduleError, resolve_target};
use orq_core::time::utc_seconds;
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WaitPlan {
    #[serde(skip)]
    pub target: DateTime<Utc>,
    #[serde(rename = "hasta")]
    pub until: String,
    #[serde(rename = "hasta_local")]
    pub until_local: String,
    #[serde(rename = "esperado_s")]
    pub expected_s: i64,
}

pub fn plan_wait(value: &str) -> Result<WaitPlan, ScheduleError> {
    let now = Utc::now();
    let target = resolve_target(value, now, &Local)?;
    Ok(WaitPlan {
        target,
        until: utc_seconds(target),
        until_local: target
            .with_timezone(&Local)
            .format("%Y-%m-%dT%H:%M:%S%:z")
            .to_string(),
        expected_s: (target - now).num_seconds(),
    })
}

pub fn wait_until(target: DateTime<Utc>, slice: Duration) {
    while let Ok(remaining) = (target - Utc::now()).to_std()
        && !remaining.is_zero()
    {
        thread::sleep(remaining.min(slice));
    }
}
