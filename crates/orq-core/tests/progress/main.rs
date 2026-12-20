use chrono::{DateTime, TimeZone, Utc};
use orq_core::plan::Plan;
use orq_core::progress::{
    DurationSample, ExecutionTask, ProgressAttempt, ProgressInput, RemainingMinutes,
    calculate_progress,
};
use serde_json::{Value, json};

fn now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 20, 12, 0, 0).unwrap()
}

fn plan(tasks: Value) -> Plan {
    Plan::from_text(&json!({ "tareas": tasks }).to_string()).unwrap()
}

fn sample(role: &str, complexity: Option<u8>, duration_s: f64) -> DurationSample {
    DurationSample {
        role: role.into(),
        complexity,
        duration_s,
    }
}

fn attempt(
    task_id: &str,
    state: &str,
    started_at: Option<&str>,
    duration_s: Option<f64>,
    notice: Option<&str>,
) -> ProgressAttempt {
    ProgressAttempt {
        task_id: task_id.into(),
        started_at: started_at.map(str::to_owned),
        duration_s,
        state: state.into(),
        notice: notice.map(str::to_owned),
    }
}

#[test]
fn empty_plan_returns_zero_and_null_remaining() {
    let report = calculate_progress(&ProgressInput {
        execution: "E0",
        execution_state: "en_curso",
        plan: &plan(json!([])),
        tasks: &[],
        attempts: &[],
        samples: &[],
        now: now(),
    });
    assert_eq!(report.percentage, 0);
    assert_eq!(report.remaining_min, None);
    assert_eq!(report.finished, 0);
    assert_eq!(report.total, 0);
    assert!(report.in_progress.is_empty());
    assert_eq!(report.text, "**Progreso: ~0 %**\nsin tareas en el plan");
}

#[test]
fn empty_history_uses_role_constants_including_unknown_role() {
    let report = calculate_progress(&ProgressInput {
        execution: "E1",
        execution_state: "en_curso",
        plan: &plan(json!([
            {"id": "EX", "fase": "exploracion", "estado": "terminado"},
            {"id": "IM", "fase": "pistas", "estado": "pendiente"},
            {"id": "IN", "fase": "integracion", "estado": "pendiente"},
            {"id": "RV", "fase": "revision", "estado": "pendiente"},
            {"id": "OT", "estado": "pendiente"}
        ])),
        tasks: &[ExecutionTask {
            id: "OT".into(),
            role: "desconocido".into(),
            complexity: None,
        }],
        attempts: &[],
        samples: &[],
        now: now(),
    });
    assert_eq!(report.finished, 1);
    assert_eq!(report.total, 5);
    assert_eq!(report.percentage, 10);
    assert_eq!(
        report.remaining_min,
        Some(RemainingMinutes { min: 30, max: 60 })
    );
    assert_eq!(
        report.text,
        "**Progreso: ~10 % · quedan ~30-60 min**\n1 de 5 tareas terminadas"
    );
}

#[test]
fn fewer_than_five_samples_fall_back_to_role_median_and_five_or_more_use_role_complexity() {
    let plan = plan(json!([
        {"id": "T1", "fase": "pistas", "estado": "terminado", "complejidad": 5},
        {"id": "T2", "fase": "pistas", "estado": "pendiente", "complejidad": 1}
    ]));
    let four_c5 = vec![
        sample("implementador", Some(5), 2000.0),
        sample("implementacion", Some(5), 2000.0),
        sample("implementacion", Some(5), 2000.0),
        sample("implementacion", Some(5), 2000.0),
        sample("implementacion", Some(1), 600.0),
    ];
    let fallback = calculate_progress(&ProgressInput {
        execution: "E1",
        execution_state: "en_curso",
        plan: &plan,
        tasks: &[],
        attempts: &[],
        samples: &four_c5,
        now: now(),
    });
    assert_eq!(fallback.percentage, 45);
    assert_eq!(
        fallback.remaining_min,
        Some(RemainingMinutes { min: 25, max: 50 })
    );

    let mut five_c5 = four_c5;
    five_c5.push(sample("implementacion", Some(5), 2000.0));
    five_c5.extend([
        sample("implementador", Some(1), 600.0),
        sample("implementacion", Some(1), 600.0),
        sample("implementacion", Some(1), 600.0),
        sample("implementacion", Some(1), 600.0),
    ]);
    let specific = calculate_progress(&ProgressInput {
        execution: "E1",
        execution_state: "en_curso",
        plan: &plan,
        tasks: &[],
        attempts: &[],
        samples: &five_c5,
        now: now(),
    });
    assert_eq!(specific.percentage, 70);
    assert_eq!(
        specific.remaining_min,
        Some(RemainingMinutes { min: 10, max: 20 })
    );
}

#[test]
fn relieved_and_withdrawn_tasks_are_excluded_while_failed_without_relief_stays_pending() {
    let report = calculate_progress(&ProgressInput {
        execution: "E1",
        execution_state: "en_curso",
        plan: &plan(json!([
            {"id": "P1", "fase": "pistas", "estado": "fallido"},
            {"id": "P1b", "fase": "pistas", "estado": "terminado", "reasignada_desde": "P1"},
            {"id": "P2", "fase": "pistas", "estado": "cancelado"},
            {"id": "P3", "fase": "pistas", "estado": "fallido", "reasignada_desde": "P3"}
        ])),
        tasks: &[],
        attempts: &[
            attempt("P1", "fallido", None, Some(500.0), None),
            attempt("P2", "cancelado", None, Some(100.0), None),
            attempt("P3", "fallido", None, Some(600.0), None),
        ],
        samples: &[],
        now: now(),
    });
    assert_eq!(report.total, 2);
    assert_eq!(report.finished, 1);
    assert!(report.in_progress.is_empty());
    assert_eq!(report.percentage, 45);
}

#[test]
fn in_progress_task_running_longer_than_weight_is_capped_at_ninety_percent() {
    let report = calculate_progress(&ProgressInput {
        execution: "E1",
        execution_state: "en_curso",
        plan: &plan(json!([
            {"id": "T1", "fase": "exploracion", "estado": "en_curso"}
        ])),
        tasks: &[],
        attempts: &[attempt(
            "T1",
            "lanzado",
            Some("2026-12-20T10:00:00+00:00"),
            None,
            None,
        )],
        samples: &[],
        now: now(),
    });
    assert_eq!(report.total, 1);
    assert_eq!(report.finished, 0);
    assert_eq!(report.in_progress, ["T1"]);
    assert_eq!(report.percentage, 80);
    assert_eq!(
        report.remaining_min,
        Some(RemainingMinutes { min: 0, max: 5 })
    );
    assert_eq!(
        report.text,
        "**Progreso: ~80 % · quedan ~0-5 min**\n0 de 1 tarea terminada · en curso: T1"
    );
}

#[test]
fn null_negative_non_finite_and_giant_durations_do_not_overflow_or_produce_nan() {
    let report = calculate_progress(&ProgressInput {
        execution: "E1",
        execution_state: "en_curso",
        plan: &plan(json!([
            {"id": "T1", "fase": "pistas", "estado": "pendiente"},
            {"id": "T2", "fase": "pistas", "estado": "en_curso"},
            {"id": "T3", "fase": "pistas", "estado": "pendiente"}
        ])),
        tasks: &[],
        attempts: &[
            attempt("T1", "cancelado", None, None, Some("pausa")),
            attempt("T1", "cancelado", None, Some(-500.0), Some("pausa")),
            attempt("T1", "cancelado", None, Some(f64::NAN), Some("pausa")),
            attempt("T1", "cancelado", None, Some(f64::INFINITY), Some("pausa")),
            attempt("T2", "lanzado", Some("fecha-invalida"), None, None),
            attempt("T3", "cancelado", None, Some(f64::MAX), Some("pausa")),
            attempt("T3", "cancelado", None, Some(f64::MAX), Some("pausa")),
        ],
        samples: &[
            sample("implementacion", Some(3), 0.0),
            sample("implementacion", Some(3), -10.0),
            sample("implementacion", Some(3), f64::NAN),
            sample("implementacion", Some(3), f64::INFINITY),
            sample("implementacion", Some(3), 604_801.0),
            sample("implementacion", Some(3), f64::MAX),
        ],
        now: now(),
    });
    assert_eq!(report.total, 3);
    assert_eq!(report.finished, 0);
    assert_eq!(report.in_progress, ["T2"]);
    assert_eq!(report.percentage, 25);
    assert_eq!(
        report.remaining_min,
        Some(RemainingMinutes { min: 15, max: 35 })
    );
}

#[test]
fn duplicate_ids_keep_last_entry_at_first_position() {
    let report = calculate_progress(&ProgressInput {
        execution: "E1",
        execution_state: "en_curso",
        plan: &plan(json!([
            {"id": "A", "fase": "pistas", "estado": "pendiente"},
            {"id": "B", "fase": "pistas", "estado": "en_curso"},
            {"id": "A", "fase": "pistas", "estado": "en_curso"},
            {"id": "C", "fase": "pistas", "estado": "terminado"}
        ])),
        tasks: &[],
        attempts: &[],
        samples: &[],
        now: now(),
    });
    assert_eq!(report.total, 3);
    assert_eq!(report.finished, 1);
    assert_eq!(report.in_progress, ["A", "B"]);
}

#[test]
fn paused_task_keeps_consecutive_pause_credit_and_ignores_prior_failures() {
    let report = calculate_progress(&ProgressInput {
        execution: "E1",
        execution_state: "en_curso",
        plan: &plan(json!([
            {"id": "P1", "fase": "pistas", "estado": "cancelado"},
            {"id": "P2", "fase": "pistas", "estado": "pendiente"}
        ])),
        tasks: &[],
        attempts: &[
            attempt("P1", "fallido", None, Some(500.0), None),
            attempt("P1", "cancelado", None, Some(200.0), Some("pausa")),
            attempt("P1", "cancelado", None, Some(150.0), Some("pausa")),
            attempt("P2", "cancelado", None, Some(300.0), Some("pausa")),
            attempt("P2", "fallido", None, Some(100.0), None),
        ],
        samples: &[],
        now: now(),
    });
    assert_eq!(report.total, 2);
    assert_eq!(report.finished, 0);
    assert!(report.in_progress.is_empty());
    assert_eq!(report.percentage, 25);
}

#[test]
fn closed_execution_reaches_hundred_while_open_execution_caps_below_hundred() {
    let all_done = plan(json!([
        {"id": "T1", "fase": "pistas", "estado": "terminado"}
    ]));
    let open = calculate_progress(&ProgressInput {
        execution: "E1",
        execution_state: "en_curso",
        plan: &all_done,
        tasks: &[],
        attempts: &[],
        samples: &[],
        now: now(),
    });
    assert!(open.percentage <= 95);
    assert_eq!(open.percentage, 90);
    assert_eq!(
        open.text,
        "**Progreso: ~90 % · quedan ~0-5 min**\n1 de 1 tarea terminada"
    );

    let closed = calculate_progress(&ProgressInput {
        execution: "E1",
        execution_state: "cerrada",
        plan: &all_done,
        tasks: &[],
        attempts: &[],
        samples: &[],
        now: now(),
    });
    assert_eq!(closed.percentage, 100);
    assert_eq!(
        closed.remaining_min,
        Some(RemainingMinutes { min: 0, max: 0 })
    );
    assert_eq!(closed.text, "**Progreso: 100 %**\n1 de 1 tarea terminada");
}

#[test]
fn formats_hours_in_half_hour_steps_and_truncates_more_than_six_in_progress_ids() {
    let long_id = format!("P1\t{}\nfin", "x".repeat(90));
    let mut tasks = vec![json!({"id": long_id, "fase": "pistas", "estado": "en_curso"})];
    for index in 2..=8 {
        tasks.push(json!({
            "id": format!("P{index}"),
            "fase": "pistas",
            "estado": "en_curso"
        }));
    }
    let report = calculate_progress(&ProgressInput {
        execution: "E1",
        execution_state: "en_curso",
        plan: &plan(Value::Array(tasks)),
        tasks: &[],
        attempts: &[],
        samples: &[sample("implementacion", None, 1500.0)],
        now: now(),
    });
    assert_eq!(report.total, 8);
    assert_eq!(report.in_progress.len(), 8);
    assert_eq!(
        report.remaining_min,
        Some(RemainingMinutes { min: 150, max: 265 })
    );
    let expected_first_id = format!("P1 {}…", "x".repeat(77));
    assert_eq!(
        report.text,
        format!(
            "**Progreso: ~0 % · quedan ~2,5-4,5 h**\n0 de 8 tareas terminadas · en curso: {expected_first_id}, P2, P3, P4, P5, P6 y 2 más"
        )
    );

    let exact_hours = calculate_progress(&ProgressInput {
        execution: "E1",
        execution_state: "en_curso",
        plan: &plan(json!([
            {"id": "H1", "fase": "pistas", "estado": "pendiente"},
            {"id": "H2", "fase": "pistas", "estado": "pendiente"}
        ])),
        tasks: &[],
        attempts: &[],
        samples: &[sample("implementacion", None, 5454.0)],
        now: now(),
    });
    assert!(
        exact_hours
            .text
            .starts_with("**Progreso: ~0 % · quedan ~2-4 h**\n")
    );
}
