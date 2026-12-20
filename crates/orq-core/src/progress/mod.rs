use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Utc};
use serde::Serialize;

use crate::plan::{Plan, Task};
use crate::text::one_line;
use crate::time::parse_utc_timestamp;

pub const PAUSE_NOTICE: &str = "pausa";
pub const CLOSING_SHARE: f64 = 0.10;
pub const ROLE_ALIASES: [(&str, &str); 3] = [
    ("implementador", "implementacion"),
    ("integrador", "integracion"),
    ("revisor", "revision"),
];

const MIN_ROLE_COMPLEXITY_SAMPLES: usize = 5;
const MAX_SAMPLE_DURATION_S: f64 = 604_800.0;
const CREDIT_CAP_RATIO: f64 = 0.9;
const REMAINING_MIN_FACTOR: f64 = 0.7;
const REMAINING_MAX_FACTOR: f64 = 1.2;
const MAX_INLINE_TASKS: usize = 6;
const MAX_TASK_ID_CHARS: usize = 80;
const MINUTES_STEP: u64 = 5;
const HOURS_THRESHOLD_MIN: u64 = 120;
const HALF_HOUR_MIN: u64 = 30;

pub fn is_pause_cut(state: &str, notice: Option<&str>) -> bool {
    state == "cancelado" && notice == Some(PAUSE_NOTICE)
}

pub fn canonical_role(role: &str) -> &str {
    ROLE_ALIASES
        .iter()
        .find(|(alias, _)| *alias == role)
        .map_or(role, |(_, canonical)| canonical)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutionTask {
    pub id: String,
    pub role: String,
    pub complexity: Option<u8>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProgressAttempt {
    pub task_id: String,
    pub started_at: Option<String>,
    pub duration_s: Option<f64>,
    pub state: String,
    pub notice: Option<String>,
}

impl ProgressAttempt {
    pub fn is_pause_cut(&self) -> bool {
        is_pause_cut(&self.state, self.notice.as_deref())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DurationSample {
    pub role: String,
    pub complexity: Option<u8>,
    pub duration_s: f64,
}

pub struct ProgressInput<'a> {
    pub execution: &'a str,
    pub execution_state: &'a str,
    pub plan: &'a Plan,
    pub tasks: &'a [ExecutionTask],
    pub attempts: &'a [ProgressAttempt],
    pub samples: &'a [DurationSample],
    pub now: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct RemainingMinutes {
    pub min: u64,
    pub max: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProgressReport {
    #[serde(rename = "ejecucion")]
    pub execution: String,
    #[serde(rename = "porcentaje")]
    pub percentage: u8,
    #[serde(rename = "restante_min")]
    pub remaining_min: Option<RemainingMinutes>,
    #[serde(rename = "terminadas")]
    pub finished: usize,
    pub total: usize,
    #[serde(rename = "en_curso")]
    pub in_progress: Vec<String>,
    #[serde(rename = "texto")]
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TaskStatus {
    Done,
    InProgress,
    Pending,
}

struct WeightIndex<'a> {
    by_role_complexity: HashMap<(&'a str, u8), f64>,
    by_role: HashMap<&'a str, f64>,
}

impl<'a> WeightIndex<'a> {
    fn from_samples(samples: &'a [DurationSample]) -> Self {
        let mut by_role_complexity_raw: HashMap<(&'a str, u8), Vec<f64>> = HashMap::new();
        let mut by_role_raw: HashMap<&'a str, Vec<f64>> = HashMap::new();
        for sample in samples {
            let Some(duration) =
                positive_seconds(sample.duration_s).filter(|&value| value <= MAX_SAMPLE_DURATION_S)
            else {
                continue;
            };
            let role = canonical_role(&sample.role);
            by_role_raw.entry(role).or_default().push(duration);
            if let Some(complexity) = valid_complexity(sample.complexity) {
                by_role_complexity_raw
                    .entry((role, complexity))
                    .or_default()
                    .push(duration);
            }
        }
        let by_role_complexity = by_role_complexity_raw
            .into_iter()
            .filter(|(_, values)| values.len() >= MIN_ROLE_COMPLEXITY_SAMPLES)
            .filter_map(|(key, values)| median(values).map(|value| (key, value)))
            .collect();
        let by_role = by_role_raw
            .into_iter()
            .filter_map(|(key, values)| median(values).map(|value| (key, value)))
            .collect();
        Self {
            by_role_complexity,
            by_role,
        }
    }

    fn weight(&self, role: &str, complexity: Option<u8>) -> f64 {
        complexity
            .and_then(|complexity| self.by_role_complexity.get(&(role, complexity)).copied())
            .or_else(|| self.by_role.get(role).copied())
            .unwrap_or_else(|| default_role_weight(role))
    }
}

pub fn calculate_progress(input: &ProgressInput<'_>) -> ProgressReport {
    let deduplicated = deduplicate_tasks(&input.plan.tasks);
    let reassigned_targets: HashSet<&str> = deduplicated
        .iter()
        .filter_map(|task| {
            task.reassigned_from
                .as_deref()
                .filter(|from| !from.is_empty() && *from != task.id)
        })
        .collect();
    let history_tasks: HashMap<&str, &ExecutionTask> = input
        .tasks
        .iter()
        .map(|task| (task.id.as_str(), task))
        .collect();
    let mut attempts_by_task: HashMap<&str, Vec<&ProgressAttempt>> = HashMap::new();
    for attempt in input.attempts {
        attempts_by_task
            .entry(attempt.task_id.as_str())
            .or_default()
            .push(attempt);
    }
    let weights = WeightIndex::from_samples(input.samples);

    let mut total = 0usize;
    let mut finished = 0usize;
    let mut in_progress = Vec::new();
    let mut total_weight = 0.0_f64;
    let mut done_weight = 0.0_f64;

    for task in deduplicated {
        let task_attempts = attempts_by_task
            .get(task.id.as_str())
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let Some(status) = task_status(task, task_attempts, &reassigned_targets) else {
            continue;
        };
        let history_task = history_tasks.get(task.id.as_str()).copied();
        let role = task_role(task, history_task);
        let complexity = valid_complexity(task.complexity)
            .or_else(|| history_task.and_then(|entry| valid_complexity(entry.complexity)));
        let weight = weights.weight(role, complexity);
        total += 1;
        total_weight += weight;
        match status {
            TaskStatus::Done => {
                finished += 1;
                done_weight += weight;
            }
            TaskStatus::InProgress | TaskStatus::Pending => {
                if status == TaskStatus::InProgress {
                    in_progress.push(task.id.clone());
                }
                done_weight += capped_credit(task_attempts, weight, input.now);
            }
        }
    }

    let (percentage, remaining_min) = if total == 0 {
        (0, None)
    } else if input.execution_state != "en_curso" && finished == total {
        (100, Some(RemainingMinutes { min: 0, max: 0 }))
    } else {
        let denominator = total_weight + CLOSING_SHARE * total_weight;
        let percentage = ((100.0 * done_weight / denominator / 5.0).round() as u8).min(19) * 5;
        let pending_seconds = (denominator - done_weight).max(0.0);
        let min = floor_multiple(pending_seconds * REMAINING_MIN_FACTOR / 60.0, MINUTES_STEP);
        let max = ceil_multiple(pending_seconds * REMAINING_MAX_FACTOR / 60.0, MINUTES_STEP);
        (percentage, Some(RemainingMinutes { min, max }))
    };

    let text = format_text(percentage, remaining_min, finished, total, &in_progress);
    ProgressReport {
        execution: input.execution.to_owned(),
        percentage,
        remaining_min,
        finished,
        total,
        in_progress,
        text,
    }
}

fn valid_complexity(complexity: Option<u8>) -> Option<u8> {
    complexity.filter(|value| (1..=5).contains(value))
}

fn positive_seconds(seconds: f64) -> Option<f64> {
    (seconds.is_finite() && seconds > 0.0).then_some(seconds)
}

fn deduplicate_tasks(tasks: &[Task]) -> Vec<&Task> {
    let mut deduplicated = Vec::with_capacity(tasks.len());
    let mut positions: HashMap<&str, usize> = HashMap::with_capacity(tasks.len());
    for task in tasks {
        if let Some(&index) = positions.get(task.id.as_str()) {
            deduplicated[index] = task;
        } else {
            positions.insert(task.id.as_str(), deduplicated.len());
            deduplicated.push(task);
        }
    }
    deduplicated
}

fn task_status(
    task: &Task,
    attempts: &[&ProgressAttempt],
    reassigned_targets: &HashSet<&str>,
) -> Option<TaskStatus> {
    let plan_state = task.state.as_deref();
    let last = attempts.last().copied();
    if plan_state == Some("terminado") {
        return Some(TaskStatus::Done);
    }
    if last.is_some_and(|attempt| attempt.state == "lanzado") {
        return Some(TaskStatus::InProgress);
    }
    if reassigned_targets.contains(task.id.as_str()) {
        return None;
    }
    if plan_state == Some("cancelado") && !last.is_some_and(|attempt| attempt.is_pause_cut()) {
        return None;
    }
    if matches!(plan_state, Some("lanzado" | "en_curso")) {
        if last.is_some_and(|attempt| attempt.state == "terminado") {
            return Some(TaskStatus::Done);
        }
        if attempts.is_empty() {
            return Some(TaskStatus::InProgress);
        }
        return Some(TaskStatus::Pending);
    }
    Some(TaskStatus::Pending)
}

fn task_role<'a>(task: &'a Task, history_task: Option<&'a ExecutionTask>) -> &'a str {
    if let Some(history_task) = history_task {
        return canonical_role(&history_task.role);
    }
    match task.phase.as_deref() {
        Some("exploracion") => "exploracion",
        Some("integracion") => "integracion",
        Some("revision") => "revision",
        _ => "implementacion",
    }
}

fn default_role_weight(role: &str) -> f64 {
    match role {
        "exploracion" | "revision" => 400.0,
        "integracion" => 800.0,
        _ => 700.0,
    }
}

fn median(mut values: Vec<f64>) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    values.sort_by(f64::total_cmp);
    let middle = values.len() / 2;
    if values.len().is_multiple_of(2) {
        Some((values[middle - 1] + values[middle]) / 2.0)
    } else {
        Some(values[middle])
    }
}

fn capped_credit(attempts: &[&ProgressAttempt], weight: f64, now: DateTime<Utc>) -> f64 {
    let (prefix, elapsed) = match attempts.split_last() {
        Some((last, prefix)) if last.state == "lanzado" => {
            let elapsed = last
                .started_at
                .as_deref()
                .and_then(|text| parse_utc_timestamp(text).ok())
                .and_then(|started| positive_seconds((now - started).as_seconds_f64()))
                .unwrap_or(0.0);
            (prefix, elapsed)
        }
        _ => (attempts, 0.0),
    };
    let paused: f64 = prefix
        .iter()
        .rev()
        .take_while(|attempt| attempt.is_pause_cut())
        .filter_map(|attempt| attempt.duration_s.and_then(positive_seconds))
        .sum();
    (elapsed + paused).min(CREDIT_CAP_RATIO * weight)
}

fn floor_multiple(value: f64, step: u64) -> u64 {
    ((value / step as f64).floor() as u64).saturating_mul(step)
}

fn ceil_multiple(value: f64, step: u64) -> u64 {
    ((value / step as f64).ceil() as u64).saturating_mul(step)
}

fn format_text(
    percentage: u8,
    remaining: Option<RemainingMinutes>,
    finished: usize,
    total: usize,
    in_progress: &[String],
) -> String {
    if total == 0 {
        return "**Progreso: ~0 %**\nsin tareas en el plan".into();
    }
    let first_line = if percentage == 100 {
        "**Progreso: 100 %**".into()
    } else if let Some(remaining) = remaining {
        format!(
            "**Progreso: ~{percentage} % · quedan {}**",
            format_remaining(remaining)
        )
    } else {
        format!("**Progreso: ~{percentage} %**")
    };
    let noun = if total == 1 {
        "tarea terminada"
    } else {
        "tareas terminadas"
    };
    let mut second_line = format!("{finished} de {total} {noun}");
    if !in_progress.is_empty() {
        let shown: Vec<String> = in_progress
            .iter()
            .take(MAX_INLINE_TASKS)
            .map(|id| one_line(id, MAX_TASK_ID_CHARS))
            .collect();
        second_line.push_str(" · en curso: ");
        second_line.push_str(&shown.join(", "));
        if in_progress.len() > MAX_INLINE_TASKS {
            let extra = in_progress.len() - MAX_INLINE_TASKS;
            second_line.push_str(&format!(" y {extra} más"));
        }
    }
    format!("{first_line}\n{second_line}")
}

fn format_remaining(remaining: RemainingMinutes) -> String {
    if remaining.max > HOURS_THRESHOLD_MIN {
        let min_half_hours = remaining.min / HALF_HOUR_MIN;
        let max_half_hours = remaining.max.div_ceil(HALF_HOUR_MIN);
        format!(
            "~{}-{} h",
            format_half_hours(min_half_hours),
            format_half_hours(max_half_hours)
        )
    } else {
        format!("~{}-{} min", remaining.min, remaining.max)
    }
}

fn format_half_hours(half_hours: u64) -> String {
    let whole = half_hours / 2;
    if half_hours.is_multiple_of(2) {
        whole.to_string()
    } else {
        format!("{whole},5")
    }
}
