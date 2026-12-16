use std::fs;
use std::path::Path;

use orq_engine::commands::context::CommandContext;
use orq_engine::providers::REGISTRY;
use orq_engine::selection_queries::{FlowFilter, QueryError, flow_metrics};
use orq_engine::store::config::{DEFAULT_POLICY, DEFAULT_PROVIDERS};
use orq_engine::store::legacy::History;
use orq_engine::store::paths::{DataRoot, Overrides, PathEnv};
use serde_json::json;
use tempfile::TempDir;

use super::{data, policy, seed};

fn context_with_corrections(dir: &Path, counts: [i64; 2]) -> CommandContext {
    let root = DataRoot::resolve(&PathEnv {
        data_dir: Some(dir.join("datos").into()),
        legacy_history: None,
        local_data: Some(dir.to_path_buf()),
    })
    .unwrap();
    fs::create_dir_all(root.path()).unwrap();
    fs::write(root.providers(), DEFAULT_PROVIDERS).unwrap();
    fs::write(root.policy(), DEFAULT_POLICY).unwrap();
    let mut history = History::open(&root.history()).unwrap();
    let assignment = seed(&mut history, &policy(), "E", 1)[0];
    for (source, count) in ["usuario", "revision"].into_iter().zip(counts) {
        history
            .record_evaluation(
                &data(json!({
                    "asignacion_id": assignment, "fuente": source, "evaluador": "claude/x",
                    "confianza": 0.9, "resultado": "exito", "correcciones": count,
                    "intervenciones_humanas": count
                })),
                None,
            )
            .unwrap();
    }
    drop(history);
    CommandContext::load(&root, Overrides::default(), &REGISTRY).unwrap()
}

fn report(counts: [i64; 2]) -> Result<orq_engine::selection_queries::FlowReport, QueryError> {
    let dir = TempDir::new().unwrap();
    let context = context_with_corrections(dir.path(), counts);
    flow_metrics(&context, FlowFilter::parse(None, None, None).unwrap())
}

#[test]
fn user_sums_up_to_the_largest_integer_are_reported() {
    let report = report([i64::MAX - 1, 1]).unwrap();
    for user in [
        &report.total.metrics.user,
        &report.executions[0].metrics.user,
    ] {
        assert_eq!(user.corrections, i64::MAX);
        assert_eq!(user.interventions, i64::MAX);
        assert_eq!(user.evaluations, 1);
    }
}

#[test]
fn user_sums_beyond_the_largest_integer_are_an_error() {
    let error = report([i64::MAX, 1]).unwrap_err();
    assert!(
        matches!(&error, QueryError::Invalid(message)
            if message == "la suma de correcciones del histórico no cabe en un entero de 64 bits"),
        "{error:?}"
    );
}
