use orq_core::plan::{Plan, PlanError, PlanValidation, validate_plan};
use serde_json::{Value, json};

fn task(id: &str, phase: &str, state: &str, files: &[&str]) -> Value {
    json!({ "id": id, "fase": phase, "estado": state, "archivos": files })
}

fn check(tasks: &[Value]) -> PlanValidation {
    let text = json!({"tareas": tasks}).to_string();
    validate_plan(&Plan::from_text(&text).unwrap())
}

#[test]
fn test_plan_valido() {
    let exploration =
        json!({"id": "E1", "fase": "exploracion", "estado": "terminado", "solo_lectura": true});
    let first = json!({"id": "P1", "fase": "pistas", "estado": "en_curso", "archivos": ["src/Header.tsx"], "modelo": "claude/claude-opus-5-5", "sesion": "a"});
    let second = json!({"id": "P2", "fase": "pistas", "estado": "en_curso", "archivos": ["src/Footer.tsx"], "modelo": "codex/gpt-6.1-sol", "sesion": "b"});
    let integration = task(
        "I1",
        "integracion",
        "pendiente",
        &["src/Header.tsx", "src/Footer.tsx"],
    );
    let result = check(&[exploration, first, second, integration]);
    assert_eq!(
        serde_json::to_string(&result).unwrap(),
        r#"{"errores":[],"avisos":[]}"#
    );
}

#[test]
fn test_propiedad_exclusiva_y_directorios_solapados() {
    let result = check(&[
        task("P1", "pistas", "en_curso", &["src/"]),
        task("P2", "pistas", "en_curso", &[r"SRC\theme.ts"]),
    ]);
    assert_eq!(
        result.errors,
        [r"P1 y P2 escriben a la vez sobre 'src/' / 'SRC\theme.ts'"]
    );
}

#[test]
fn test_comodines_prohibidos() {
    let result = check(&[task("P1", "pistas", "en_curso", &["src/**", "test?.rs"])]);
    assert_eq!(
        result.errors,
        [
            "P1: 'src/**' usa comodines; enumera los archivos propios",
            "P1: 'test?.rs' usa comodines; enumera los archivos propios"
        ]
    );
}

#[test]
fn test_integracion_serial() {
    let mut tasks = vec![
        task("P1", "pistas", "en_curso", &["a.ts"]),
        task("I1", "integracion", "en_curso", &["b.ts"]),
    ];
    assert_eq!(
        check(&tasks).errors,
        ["I1: integración iniciada con escritores sin terminar: 'P1'"]
    );
    tasks.push(task("I2", "integracion", "en_curso", &["c.ts"]));
    assert_eq!(
        check(&tasks).errors,
        [
            "más de un integrador activo: la integración es serial",
            "I1: integración iniciada con escritores sin terminar: 'P1'",
            "I2: integración iniciada con escritores sin terminar: 'P1'"
        ]
    );
}

#[test]
fn test_revision_independiente_de_solo_lectura() {
    let author = json!({"id": "P1", "fase": "pistas", "estado": "terminado", "archivos": ["a.ts"], "modelo": "codex/gpt-6.1-sol", "sesion": "s1"});
    let check_review = |review| check(&[author.clone(), review]);
    let writable_review = json!({"id": "R1", "fase": "revision", "estado": "en_curso", "solo_lectura": false, "archivos": ["a.ts"]});
    assert_eq!(
        check_review(writable_review).errors,
        [
            "R1: revision debe ser de solo lectura",
            "R1: revision no posee archivos del producto"
        ]
    );
    let shared_session = json!({"id": "R1", "fase": "revision", "estado": "en_curso", "solo_lectura": true, "sesion": "s1"});
    assert_eq!(
        check_review(shared_session).errors,
        ["R1: el revisor reutiliza la sesión de un autor"]
    );
    let shared_model = json!({"id": "R1", "fase": "revision", "estado": "en_curso", "solo_lectura": true, "sesion": "s2", "modelo": "codex/gpt-6.1-sol"});
    let result = check_review(shared_model);
    assert!(result.errors.is_empty());
    assert_eq!(
        result.warnings,
        [
            "R1: mismo modelo que un autor; sesión nueva obligatoria y, si hay cuota, preferir otro proveedor"
        ]
    );
}

#[test]
fn test_relevo_solo_tras_confirmar_fin() {
    let mut tasks = vec![
        task("P1", "pistas", "en_curso", &["src/Header.tsx"]),
        json!({"id": "P1b", "fase": "pistas", "estado": "lanzado", "archivos": ["src/Header.tsx"], "reasignada_desde": "P1"}),
    ];
    assert_eq!(
        check(&tasks).errors,
        [
            "P1b: relevo de P1 antes de confirmar que el escritor anterior terminó",
            "P1 y P1b escriben a la vez sobre 'src/Header.tsx' / 'src/Header.tsx'"
        ]
    );
    tasks[0]["estado"] = json!("fallido");
    assert!(check(&tasks).errors.is_empty());
}

#[test]
fn missing_task_id_names_the_missing_key() {
    let error = Plan::from_text(r#"{"tareas":[{"fase":"pistas"}]}"#).unwrap_err();
    assert!(matches!(error, PlanError::MissingTaskId));
    assert_eq!(error.to_string(), "plan: falta 'id' en una tarea");
}

#[test]
fn plan_paths_preserve_posix_roots_and_parent_segments() {
    let result = check(&[
        task(
            "P1",
            "pistas",
            "en_curso",
            &["./src/.//theme/", "/abs", "//net", "a/../b", "pkg"],
        ),
        task(
            "P2",
            "pistas",
            "en_curso",
            &["SRC/theme/x", "abs/x", "/net/x", "b/x", "pkg-other"],
        ),
    ]);
    assert_eq!(
        result.errors,
        ["P1 y P2 escriben a la vez sobre './src/.//theme/' / 'SRC/theme/x'"]
    );
    let result = check(&[
        task("P1", "pistas", "en_curso", &["."]),
        task("P2", "pistas", "en_curso", &["/abs/x", "relative/x"]),
    ]);
    assert_eq!(
        result.errors,
        ["P1 y P2 escriben a la vez sobre '.' / 'relative/x'"]
    );
}

#[test]
fn pending_handoff_unknown_track_state_and_absent_review_model_are_reported() {
    let result = check(&[
        json!({"id": "P1", "fase": "pistas"}),
        json!({"id": "P2", "fase": "pistas", "estado": "pendiente", "reasignada_desde": "missing"}),
        task("I1", "integracion", "lanzado", &[]),
        json!({"id": "R1", "fase": "revision", "solo_lectura": true}),
    ]);
    assert_eq!(
        result.errors,
        [
            "P2: relevo de missing antes de confirmar que el escritor anterior terminó",
            "I1: integración iniciada con escritores sin terminar: 'P1', 'P2'"
        ]
    );
    assert_eq!(result.warnings.len(), 1);
}

#[test]
fn plan_defaults_absent_task_lists_and_requires_boolean_read_only() {
    for tasks in ["null", "[]"] {
        let plan = Plan::from_text(&format!(r#"{{"tareas":{tasks}}}"#)).unwrap();
        assert_eq!(validate_plan(&plan), PlanValidation::default());
    }
    for tasks in ["false", "0", "\"\"", "{}"] {
        let error = Plan::from_text(&format!(r#"{{"tareas":{tasks}}}"#)).unwrap_err();
        assert!(
            matches!(error, PlanError::InvalidDocument { .. }),
            "{tasks}"
        );
    }
    let result = check(&[
        json!({"id": "E1", "fase": "exploracion", "solo_lectura": null}),
        json!({"id": "R1", "fase": "revision", "solo_lectura": true}),
    ]);
    assert_eq!(result.errors, ["E1: exploracion debe ser de solo lectura"]);
    let error = Plan::from_text(r#"{"tareas":[{"id":"R1","fase":"revision","solo_lectura":1}]}"#)
        .unwrap_err();
    assert!(matches!(error, PlanError::InvalidFlag(_)));
    assert_eq!(
        error.to_string(),
        "plan: solo_lectura: tipo no válido (número), se esperaba un booleano"
    );
}

#[test]
fn plan_errors_follow_the_document_order_of_the_first_failing_task() {
    let cases = [
        (r#"{"tareas":[{"archivos":1}]}"#, "invalid"),
        (
            r#"{"tareas":[{"id":"A","archivos":1},{"fase":"x"}]}"#,
            "invalid",
        ),
        (
            r#"{"tareas":[{"fase":"x"},{"id":"A","archivos":1}]}"#,
            "missing",
        ),
        (r#"{"tareas":[{"solo_lectura":"si","archivos":1}]}"#, "flag"),
        (
            r#"{"tareas":[{"archivos":1,"solo_lectura":"si"}]}"#,
            "invalid",
        ),
        (r#"{"tareas":[{"solo_lectura":"si"}]}"#, "flag"),
        (r#"{"tareas":[["P1",null,null,[],"si"]]}"#, "flag"),
        (r#"{"tareas":[["P1",null,null,1,"si"]]}"#, "invalid"),
        (r#"{"tareas":[[]]}"#, "invalid"),
        (r#"[[{}]]"#, "missing"),
        (r#"[[{"solo_lectura":"si"}]]"#, "flag"),
        (r#"[[["P1",null,null,[],"si"]]]"#, "flag"),
    ];
    for (text, expected) in cases {
        let kind = match Plan::from_text(text).unwrap_err() {
            PlanError::MissingTaskId => "missing",
            PlanError::InvalidFlag(message) => {
                assert_eq!(
                    message,
                    "solo_lectura: tipo no válido (cadena), se esperaba un booleano"
                );
                "flag"
            }
            PlanError::InvalidDocument { .. } => "invalid",
        };
        assert_eq!(kind, expected, "{text}");
    }
    let plan = Plan::from_text(r#"{"tareas":[["P1",null,null,["a"],true]]}"#).unwrap();
    assert!(plan.tasks[0].read_only);
    assert_eq!(
        Plan::from_text(r#"[[{"id":"A"}]]"#).unwrap().tasks[0].id,
        "A"
    );
}

#[test]
fn complexity_is_optional_and_invalid_values_do_not_change_validation() {
    let valid = Plan::from_text(
        r#"{"tareas":[
            {"id":"P1","fase":"pistas","estado":"en_curso","archivos":["a.rs"],"complejidad":1},
            {"id":"P2","fase":"pistas","estado":"pendiente","archivos":["b.rs"],"complejidad":5},
            ["P3","pistas","pendiente",["c.rs"],false,null,null,null,4]
        ]}"#,
    )
    .unwrap();
    assert_eq!(
        valid
            .tasks
            .iter()
            .map(|task| task.complexity)
            .collect::<Vec<_>>(),
        [Some(1), Some(5), Some(4)]
    );
    assert_eq!(validate_plan(&valid), PlanValidation::default());

    for invalid in [
        "null", "0", "6", "-2", "2.5", "3.0", "\"alta\"", "true", "[]", "{}",
    ] {
        let with_invalid = Plan::from_text(&format!(
            r#"{{"tareas":[{{"id":"P1","fase":"pistas","estado":"en_curso","archivos":["a.rs"],"complejidad":{invalid}}}]}}"#
        ))
        .unwrap();
        let baseline = Plan::from_text(
            r#"{"tareas":[{"id":"P1","fase":"pistas","estado":"en_curso","archivos":["a.rs"]}]}"#,
        )
        .unwrap();
        assert_eq!(with_invalid.tasks[0].complexity, None, "{invalid}");
        assert_eq!(
            validate_plan(&with_invalid),
            validate_plan(&baseline),
            "{invalid}"
        );
        let positional = Plan::from_text(&format!(
            r#"{{"tareas":[["P1","pistas","en_curso",["a.rs"],false,null,null,null,{invalid}]]}}"#
        ))
        .unwrap();
        assert_eq!(positional.tasks[0].complexity, None, "{invalid}");
        assert_eq!(
            validate_plan(&positional),
            validate_plan(&baseline),
            "{invalid}"
        );
    }

    let missing_id =
        Plan::from_text(r#"{"tareas":[{"fase":"pistas","complejidad":"mala"}]}"#).unwrap_err();
    assert!(matches!(missing_id, PlanError::MissingTaskId));
    let invalid_flag =
        Plan::from_text(r#"{"tareas":[{"id":"A","complejidad":"mala","solo_lectura":"si"}]}"#)
            .unwrap_err();
    assert!(matches!(invalid_flag, PlanError::InvalidFlag(_)));
}
