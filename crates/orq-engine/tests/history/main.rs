mod metrics;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use orq_core::config::{CRITICALITIES, Policy};
use orq_core::selection::ExecutionMode;
use orq_engine::commands::CommandError;
use orq_engine::commands::awake::{AwakeEnd, AwakeRequest, stay_awake};
use orq_engine::store::history::{
    History, HistoryError, ModelKey, SCHEMA_V1, SCHEMA_V2, SCHEMA_VERSION,
};
use orq_engine::store::paths::{DataRoot, PathEnv};
use rusqlite::Connection;
use serde_json::{Map, Value, json};
use tempfile::TempDir;

static COUNTER: AtomicUsize = AtomicUsize::new(1);
const SEED_DATE: &str = "2026-11-04T12:00:00+00:00";

struct Fixture {
    dir: TempDir,
    path: PathBuf,
    history: History,
    policy: Policy,
}

impl Fixture {
    fn new() -> Self {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("h.sqlite3");
        let history = History::open(&path).unwrap();
        Self {
            dir,
            path,
            history,
            policy: policy(),
        }
    }

    fn raw(&self) -> Connection {
        Connection::open(&self.path).unwrap()
    }

    fn task(&mut self, value: Value) -> Result<(), HistoryError> {
        self.history
            .record_task(&data(value), &self.policy.taxonomy, CRITICALITIES)
    }

    fn close(&mut self, id: i64, value: Value) -> Result<(), HistoryError> {
        let causes = causes(&self.policy);
        self.history
            .close_assignment(&id.into(), &data(value), &causes)
    }

    fn seed(&mut self, execution: &str, count: usize) -> Vec<i64> {
        seed(&mut self.history, &self.policy, execution, count)
    }
}

fn policy() -> Policy {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("defaults/politica.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn causes(policy: &Policy) -> Vec<&str> {
    policy
        .escalation
        .causes
        .keys()
        .map(String::as_str)
        .collect()
}

fn data(value: Value) -> Map<String, Value> {
    value.as_object().unwrap().clone()
}

fn rejected(result: Result<impl std::fmt::Debug, HistoryError>) -> String {
    match result {
        Err(HistoryError::Rejected(message)) => message,
        other => panic!("se esperaba ErrorHistorico: {other:?}"),
    }
}

fn seed(history: &mut History, policy: &Policy, execution: &str, count: usize) -> Vec<i64> {
    history
        .record_execution(&data(json!({
            "id": execution, "orquestador_proveedor": "claude", "orquestador_modelo": "x"
        })))
        .unwrap();
    (0..count)
        .map(|_| {
            let task = format!("H{}", COUNTER.fetch_add(1, Ordering::Relaxed));
            history
                .record_task(
                    &data(json!({
                        "ejecucion_id": execution, "id": task, "rol": "implementacion",
                        "categorias": ["testing"], "complejidad": 3, "criticidad": "media"
                    })),
                    &policy.taxonomy,
                    CRITICALITIES,
                )
                .unwrap();
            let id = history
                .record_assignment(&data(json!({
                    "ejecucion_id": execution, "tarea_id": task, "proveedor": "codex",
                    "modelo": "gpt-6.1-sol", "version_modelo": "6.1", "familia": "gpt-sol",
                    "adaptador": "simulado", "inicio": SEED_DATE
                })))
                .unwrap();
            history
                .close_assignment(
                    &id.into(),
                    &data(json!({
                        "estado": "terminado", "causa_fallo": null, "fin": SEED_DATE, "duracion_s": 600
                    })),
                    &causes(policy),
                )
                .unwrap();
            history
                .record_evaluation(&data(json!({
                    "asignacion_id": id, "fuente": "objetiva", "confianza": 0.9, "resultado": "exito",
                    "calidad": 0.9, "cumplimiento_requisitos": 0.9, "cumplimiento_instrucciones": 0.9,
                    "correcciones": 0, "fecha": SEED_DATE
                })), None)
                .unwrap();
            id
        })
        .collect()
}

fn launch(
    fixture: &mut Fixture,
    execution: &str,
    provider: &str,
    model: &str,
) -> Result<i64, HistoryError> {
    fixture.history.record_assignment(&data(json!({
        "ejecucion_id": execution, "tarea_id": "T", "proveedor": provider, "modelo": model,
        "adaptador": format!("{provider}-cli")
    })))
}

fn execution(fixture: &mut Fixture, id: &str, provider: &str, model: &str) {
    fixture
        .history
        .record_execution(&data(json!({
            "id": id, "orquestador_proveedor": provider, "orquestador_modelo": model
        })))
        .unwrap();
}

fn older_database(path: &Path, schema: &str, version: i64, execution: &str) {
    let raw = Connection::open(path).unwrap();
    raw.execute_batch(schema).unwrap();
    raw.pragma_update(None, "user_version", version).unwrap();
    raw.execute(
        "INSERT INTO ejecuciones (id, fecha, orquestador_proveedor, orquestador_modelo) \
         VALUES (?, '2026-11-05T10:00:00+00:00', 'claude', 'claude-opus-5-5')",
        [execution],
    )
    .unwrap();
}

#[test]
fn test_version_de_esquema() {
    let fixture = Fixture::new();
    let version: i64 = fixture
        .raw()
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    assert_eq!(version, SCHEMA_VERSION);
    fixture
        .raw()
        .pragma_update(None, "user_version", SCHEMA_VERSION + 1)
        .unwrap();
    assert_eq!(
        rejected(History::open(&fixture.path).map(drop)),
        format!(
            "histórico con esquema {}, más nuevo que este código ({SCHEMA_VERSION})",
            SCHEMA_VERSION + 1
        )
    );
}

#[test]
fn test_persistencia_concurrente() {
    let fixture = Fixture::new();
    let total: i64 = thread::scope(|scope| {
        let writers: Vec<_> = (0..4)
            .map(|writer| {
                let path = &fixture.path;
                let policy = &fixture.policy;
                scope.spawn(move || {
                    let mut history = History::open(path).unwrap();
                    seed(&mut history, policy, &format!("E{writer}"), 15).len() as i64
                })
            })
            .collect();
        writers
            .into_iter()
            .map(|writer| writer.join().unwrap())
            .sum()
    });
    let raw = fixture.raw();
    let joined: i64 = raw
        .query_row(
            "SELECT COUNT(*) FROM asignaciones a JOIN evaluaciones e ON e.asignacion_id=a.id",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(joined, total);
    let integrity: String = raw
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .unwrap();
    assert_eq!(integrity, "ok");
}

#[test]
fn test_autoevaluacion_del_trabajador_rechazada() {
    let mut fixture = Fixture::new();
    let id = fixture.seed("E-hist", 1)[0];
    let message = rejected(fixture.history.record_evaluation(
        &data(json!({
            "asignacion_id": id, "fuente": "trabajador", "confianza": 1, "resultado": "exito"
        })),
        None,
    ));
    assert_eq!(
        message,
        "la autoevaluación del trabajador no se registra como evaluación"
    );
}

#[test]
fn test_revision_del_mismo_modelo_no_es_independiente() {
    let mut fixture = Fixture::new();
    let id = fixture.seed("E-hist", 1)[0];
    let message = rejected(fixture.history.record_evaluation(
        &data(json!({
            "asignacion_id": id, "fuente": "revision", "confianza": 1, "resultado": "exito",
            "evaluador": "codex/gpt-6.1-sol"
        })),
        None,
    ));
    assert_eq!(
        message,
        "una revisión del mismo modelo que implementó no cuenta como independiente"
    );
}

#[test]
fn closing_only_a_launched_assignment_never_overwrites_a_closed_one() {
    let mut fixture = Fixture::new();
    execution(&mut fixture, "E", "codex", "sol");
    fixture
        .task(json!({
            "ejecucion_id": "E", "id": "T", "rol": "implementacion",
            "categorias": ["testing"], "complejidad": 2, "criticidad": "baja"
        }))
        .unwrap();
    let id = launch(&mut fixture, "E", "codex", "gpt-6.1-sol").unwrap();
    let policy = policy();
    let causes = causes(&policy);
    let failed =
        data(json!({"estado": "fallido", "causa_fallo": "infraestructura", "duracion_s": 0}));
    fixture
        .close(
            id,
            json!({"estado": "terminado", "duracion_s": 42, "metricas": {"turnos": 3}}),
        )
        .unwrap();
    assert!(
        !fixture
            .history
            .close_if_launched(&id.into(), &failed, &causes)
            .unwrap()
    );
    let row: (String, f64, String) = fixture
        .raw()
        .query_row(
            "SELECT estado, duracion_s, metricas FROM asignaciones WHERE id=?",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(row, ("terminado".into(), 42.0, r#"{"turnos":3}"#.into()));
    let relaunched = launch(&mut fixture, "E", "codex", "gpt-6.1-sol").unwrap();
    assert!(
        fixture
            .history
            .close_if_launched(&relaunched.into(), &failed, &causes)
            .unwrap()
    );
}

#[test]
fn test_no_evalua_antes_del_cierre() {
    let mut fixture = Fixture::new();
    execution(&mut fixture, "E", "codex", "sol");
    fixture
        .task(json!({
            "ejecucion_id": "E", "id": "T", "rol": "implementacion",
            "categorias": ["testing"], "complejidad": 2, "criticidad": "baja"
        }))
        .unwrap();
    let id = launch(&mut fixture, "E", "codex", "gpt-6.1-sol").unwrap();
    let message = rejected(fixture.history.record_evaluation(
        &data(json!({
            "asignacion_id": id, "fuente": "orquestador", "confianza": 1, "resultado": "exito"
        })),
        None,
    ));
    assert_eq!(
        message,
        "evalúa tras cerrar la asignación, no cuando el trabajador dice haber terminado"
    );
    assert_eq!(
        fixture.history.in_flight("E").unwrap(),
        BTreeMap::from([("codex".to_owned(), 1)])
    );
}

#[test]
fn test_privacidad() {
    let mut fixture = Fixture::new();
    let id = fixture.seed("E-hist", 1)[0];
    let secret = format!("clave sk-{}", "a".repeat(30));
    for notes in [secret, "x".repeat(600)] {
        rejected(fixture.history.record_evaluation(&data(json!({
            "asignacion_id": id, "fuente": "usuario", "confianza": 1, "resultado": "exito", "notas": notes
        })), None));
    }
    rejected(fixture.task(json!({
        "ejecucion_id": "E-hist", "id": "X", "rol": "implementacion",
        "categorias": ["inexistente"], "complejidad": 2, "criticidad": "baja"
    })));
}

#[test]
fn test_ejecucion_interrumpida_y_reanudada() {
    let mut fixture = Fixture::new();
    execution(&mut fixture, "E", "claude", "opus");
    fixture
        .task(json!({
            "ejecucion_id": "E", "id": "T", "rol": "implementacion",
            "categorias": ["testing"], "complejidad": 2, "criticidad": "baja"
        }))
        .unwrap();
    let first = launch(&mut fixture, "E", "claude", "claude-opus-5-5").unwrap();
    assert!(
        fixture
            .history
            .assignments_with_evaluations(None, None)
            .unwrap()
            .is_empty()
    );
    fixture
        .close(
            first,
            json!({"estado": "cancelado", "causa_fallo": "infraestructura"}),
        )
        .unwrap();
    let second = launch(&mut fixture, "E", "claude", "claude-opus-5-5").unwrap();
    let attempts: Vec<Value> = fixture
        .history
        .attempts("E", &"T".into())
        .unwrap()
        .into_iter()
        .map(|row| row["id"].clone())
        .collect();
    assert_eq!(attempts, [json!(first), json!(second)]);
    fixture
        .task(json!({
            "ejecucion_id": "E", "id": "T", "rol": "implementacion",
            "categorias": ["testing", "debugging"], "complejidad": 3, "criticidad": "media"
        }))
        .unwrap();
    let raw = fixture.raw();
    let complexity: i64 = raw
        .query_row("SELECT complejidad FROM tareas WHERE id='T'", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(complexity, 3);
    let attempt: i64 = raw
        .query_row(
            "SELECT intento FROM asignaciones WHERE id=?",
            [second],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(attempt, 2);
}

#[test]
fn test_cuota_distingue_observado_de_estimado() {
    let mut fixture = Fixture::new();
    let id = fixture.seed("E-hist", 1)[0];
    let message = rejected(fixture.close(
        id,
        json!({"estado": "terminado", "metricas": {"cuota": [{"delta_pct": 2}]}}),
    ));
    assert_eq!(
        message,
        "cierre.metricas.cuota[]: indica 'observado': true|false"
    );
}

#[test]
fn test_wal_activo() {
    let fixture = Fixture::new();
    let mode: String = fixture
        .raw()
        .pragma_query_value(None, "journal_mode", |row| row.get(0))
        .unwrap();
    assert_eq!(mode.to_lowercase(), "wal");
}

#[test]
fn test_migracion_v1_a_v2() {
    let fixture = Fixture::new();
    let path = fixture.dir.path().join("v1.sqlite3");
    older_database(&path, SCHEMA_V1, 1, "E1");
    let mut history = History::open(&path).unwrap();
    let raw = Connection::open(&path).unwrap();
    let version: i64 = raw
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    assert_eq!(version, SCHEMA_VERSION);
    let executions: i64 = raw
        .query_row("SELECT COUNT(*) FROM ejecuciones", [], |row| row.get(0))
        .unwrap();
    assert_eq!(executions, 1);
    history
        .ban_model("antigravity", "gemini-4-neon", "", Some("no usar"))
        .unwrap();
    assert_eq!(
        history
            .ban_reason("antigravity", "gemini-4-neon", "4")
            .unwrap()
            .as_deref(),
        Some("no usar")
    );
}

#[test]
fn test_autorizacion_y_baneo_modelos() {
    let mut fixture = Fixture::new();
    let history = &mut fixture.history;
    assert!(history.model_states().unwrap().authorized.is_empty());
    history
        .authorize_model(
            "antigravity",
            "gemini-4-neon",
            "4",
            Some("primera prueba"),
            false,
        )
        .unwrap();
    let key = ModelKey {
        provider: "antigravity".into(),
        model: "gemini-4-neon".into(),
        version: "4".into(),
    };
    assert!(history.model_states().unwrap().authorized.contains(&key));
    assert_eq!(
        history
            .ban_reason("antigravity", "gemini-4-neon", "4")
            .unwrap(),
        None
    );

    history
        .ban_model(
            "antigravity",
            "gemini-4-neon",
            "",
            Some("no quiero usarlo nunca"),
        )
        .unwrap();
    assert!(
        history
            .ban_reason("antigravity", "gemini-4-neon", "4")
            .unwrap()
            .is_some()
    );
    assert!(
        history
            .ban_reason("antigravity", "gemini-4-neon", "4.5")
            .unwrap()
            .is_some()
    );
    rejected(history.authorize_model("antigravity", "gemini-4-neon", "4", None, false));
    execution(&mut fixture, "E-ban", "claude", "x");
    fixture
        .task(json!({
            "ejecucion_id": "E-ban", "id": "T1", "rol": "implementacion",
            "categorias": ["testing"], "complejidad": 2, "criticidad": "baja"
        }))
        .unwrap();
    rejected(fixture.history.record_assignment(&data(json!({
        "ejecucion_id": "E-ban", "tarea_id": "T1", "proveedor": "antigravity",
        "modelo": "gemini-4-neon", "version_modelo": "4", "adaptador": "antigravity-cli"
    }))));
    let history = &mut fixture.history;
    assert!(
        history
            .registered_models()
            .unwrap()
            .iter()
            .any(|row| row.model == "gemini-4-neon" && row.state == "baneado")
    );
    assert_eq!(
        history.unban_model("antigravity", "gemini-4-neon").unwrap(),
        1
    );
    assert_eq!(
        history
            .ban_reason("antigravity", "gemini-4-neon", "4")
            .unwrap(),
        None
    );
}

#[test]
fn test_migracion_v2_a_v3_y_pid() {
    let fixture = Fixture::new();
    let path = fixture.dir.path().join("v2.sqlite3");
    older_database(&path, &format!("{SCHEMA_V1}{SCHEMA_V2}"), 2, "E2");
    let mut history = History::open(&path).unwrap();
    let version: i64 = Connection::open(&path)
        .unwrap()
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    assert_eq!(version, SCHEMA_VERSION);
    history
        .record_task(
            &data(json!({
                "ejecucion_id": "E2", "id": "T1", "rol": "implementacion",
                "categorias": ["testing"], "complejidad": 2, "criticidad": "baja"
            })),
            &fixture.policy.taxonomy,
            CRITICALITIES,
        )
        .unwrap();
    let id = history
        .record_assignment(&data(json!({
            "ejecucion_id": "E2", "tarea_id": "T1", "proveedor": "codex",
            "modelo": "gpt-6.1-sol", "adaptador": "codex-cli"
        })))
        .unwrap();
    history.update_assignment_pid(id, 12345).unwrap();
    let detail = history.in_flight_detail(Some("E2")).unwrap();
    assert_eq!(detail.len(), 1);
    assert_eq!(detail[0]["pid"], 12345);
}

#[test]
fn test_validacion_registrar_asignacion_sin_traza_sqlite() {
    let mut fixture = Fixture::new();
    execution(&mut fixture, "E-val", "claude", "x");
    let assignment = |task: &str, escalated: Value| {
        data(json!({
            "ejecucion_id": "E-val", "tarea_id": task, "proveedor": "codex",
            "modelo": "gpt-6.1-sol", "adaptador": "codex-cli", "escalado_desde": escalated
        }))
    };
    let missing_task = rejected(
        fixture
            .history
            .record_assignment(&assignment("NO-EXISTE", Value::Null)),
    );
    assert!(missing_task.contains("registra antes la tarea"));
    fixture
        .task(json!({
            "ejecucion_id": "E-val", "id": "T1", "rol": "implementacion",
            "categorias": ["testing"], "complejidad": 2, "criticidad": "baja"
        }))
        .unwrap();
    for escalated in [json!("T0"), json!(999)] {
        let message = rejected(
            fixture
                .history
                .record_assignment(&assignment("T1", escalated)),
        );
        assert!(message.contains("escalado_desde es el ID de la asignación anterior"));
    }
}

fn column(fixture: &Fixture, sql: &str, id: i64) -> Value {
    fixture
        .raw()
        .query_row(sql, [id], |row| {
            Ok(match row.get_ref(0)? {
                rusqlite::types::ValueRef::Null => Value::Null,
                rusqlite::types::ValueRef::Integer(value) => value.into(),
                rusqlite::types::ValueRef::Real(value) => value.into(),
                rusqlite::types::ValueRef::Text(value) | rusqlite::types::ValueRef::Blob(value) => {
                    String::from_utf8_lossy(value).into_owned().into()
                }
            })
        })
        .unwrap()
}

#[test]
fn literal_messages_name_the_rejected_values() {
    let mut fixture = Fixture::new();
    let id = fixture.seed("E-hist", 1)[0];
    let task = |extra: Value| {
        let mut task = json!({
            "ejecucion_id": "E-hist", "id": "M", "rol": "implementacion",
            "categorias": ["testing"], "complejidad": 2, "criticidad": "baja"
        });
        task.as_object_mut().unwrap().extend(data(extra));
        task
    };
    let cases = [
        (
            task(json!({"categorias": []})),
            "tarea.categorias: lista no vacía".to_owned(),
        ),
        (
            task(json!({"categorias": ["testing", "inexistente", 5]})),
            "tarea.categorias: [\"inexistente\",5] no están en la taxonomía ('arquitectura', \
             'bases-de-datos', 'debugging', 'devops', 'documentacion', 'implementacion', \
             'integracion-apis', 'investigacion', 'refactorizacion', 'rendimiento', 'revision', \
             'seguridad', 'testing')"
                .to_owned(),
        ),
        (
            task(json!({"criticidad": "urgente", "categorias": ["inexistente"]})),
            "tarea.categorias: 'inexistente' no están en la taxonomía ('arquitectura', \
             'bases-de-datos', 'debugging', 'devops', 'documentacion', 'implementacion', \
             'integracion-apis', 'investigacion', 'refactorizacion', 'rendimiento', 'revision', \
             'seguridad', 'testing')"
                .to_owned(),
        ),
        (
            task(json!({"subcategoria": "visual"})),
            "tarea.subcategoria: 'visual' no pertenece a 'testing'".to_owned(),
        ),
        (
            task(json!({"criticidad": "urgente"})),
            "tarea.criticidad: una de 'baja', 'media', 'alta', 'critica'".to_owned(),
        ),
        (
            task(json!({"complejidad": true})),
            "tarea.complejidad: entero 1-5".to_owned(),
        ),
        (
            task(json!({"complejidad": 2.0})),
            "tarea.complejidad: entero 1-5".to_owned(),
        ),
        (
            task(json!({"complejidad": 6})),
            "tarea.complejidad: entero 1-5".to_owned(),
        ),
        (
            task(json!({"descripcion": "d".repeat(201)})),
            "descripcion: máximo 200 caracteres; guarda el detalle en el scratchpad".to_owned(),
        ),
        (
            task(json!({"descripcion": "ñ".repeat(201)})),
            "descripcion: máximo 200 caracteres; guarda el detalle en el scratchpad".to_owned(),
        ),
        (
            task(json!({"descripcion": 7})),
            "descripcion: debe ser texto".to_owned(),
        ),
    ];
    for (value, expected) in cases {
        assert_eq!(rejected(fixture.task(value)), expected);
    }
    fixture
        .task(task(json!({"id": "M200", "descripcion": "ñ".repeat(200)})))
        .unwrap();
    let mut missing = task(json!({}));
    missing.as_object_mut().unwrap().remove("ejecucion_id");
    assert_eq!(
        fixture.task(missing).unwrap_err().to_string(),
        "falta 'ejecucion_id'"
    );

    assert_eq!(
        rejected(fixture.history.record_execution(&data(json!({
            "id": "E", "orquestador_proveedor": "", "orquestador_modelo": "m"
        })))),
        "ejecucion.orquestador_proveedor es obligatorio"
    );
    assert_eq!(
        rejected(fixture.history.record_execution(&data(json!({
            "id": "E", "orquestador_proveedor": "p", "orquestador_modelo": "m",
            "scratchpad": format!("ghp_{}", "A".repeat(20))
        })))),
        "scratchpad: parece contener un secreto; no se registra"
    );

    let assignment = |extra: Value| {
        let mut assignment = json!({
            "ejecucion_id": "E-hist", "tarea_id": "M", "proveedor": "codex",
            "modelo": "gpt-6.1-sol", "adaptador": "codex-cli"
        });
        assignment.as_object_mut().unwrap().extend(data(extra));
        data(assignment)
    };
    fixture.task(task(json!({}))).unwrap();
    let cases = [
        (
            json!({"adaptador": null}),
            "asignacion.adaptador es obligatorio",
        ),
        (
            json!({"seleccion_id": "S1"}),
            "asignacion.seleccion_id: debe ser un entero positivo (es el ID numérico de la selección)",
        ),
        (
            json!({"pid": 0}),
            "asignacion.pid: debe ser un entero positivo",
        ),
        (
            json!({"ejecucion_id": "NO"}),
            "ejecución 'NO' no registrada: registra antes la ejecución con 'registrar ejecucion'",
        ),
        (
            json!({"tarea_id": "NO"}),
            "tarea 'NO' no registrada en 'E-hist': registra antes la tarea con 'registrar tarea' o \
             'seleccionar --registrar'",
        ),
        (
            json!({"escalado_desde": 999}),
            "asignacion.escalado_desde=999 no existe (escalado_desde es el ID de la asignación anterior)",
        ),
        (
            json!({"seleccion_id": 5}),
            "asignacion.seleccion_id=5 no existe",
        ),
    ];
    for (extra, expected) in cases {
        assert_eq!(
            rejected(fixture.history.record_assignment(&assignment(extra))),
            expected
        );
    }
    fixture
        .history
        .ban_model("codex", "gpt-6.1-sol", "6.1", Some("versión retirada"))
        .unwrap();
    assert_eq!(
        rejected(
            fixture
                .history
                .record_assignment(&assignment(json!({"version_modelo": "6.1"})))
        ),
        "codex/gpt-6.1-sol está baneado por el usuario: versión retirada"
    );
    assert_eq!(
        rejected(
            fixture
                .history
                .authorize_model("codex", "gpt-6.1-sol", "6.1", None, false)
        ),
        "codex/gpt-6.1-sol está baneado por el usuario (versión retirada); usa 'modelo desbanear' si \
         quieres levantarlo"
    );

    let cases = [
        (
            json!({"estado": "lanzado"}),
            "cierre.estado: uno de 'terminado', 'fallido', 'timeout', 'cancelado'",
        ),
        (
            json!({"estado": "fallido", "causa_fallo": "otra"}),
            "cierre.causa_fallo: una de 'capacidad', 'comprension', 'cuota', 'implementacion', \
             'infraestructura', 'integracion', 'permisos'",
        ),
        (
            json!({"estado": "terminado", "metricas": []}),
            "cierre.metricas: objeto",
        ),
        (
            json!({"estado": "terminado", "evidencias": vec!["e"; 21]}),
            "evidencias: lista de hasta 20 referencias",
        ),
        (
            json!({"estado": "terminado", "evidencias": [3]}),
            "evidencias[]: debe ser texto",
        ),
    ];
    for (value, expected) in cases {
        assert_eq!(rejected(fixture.close(id, value)), expected);
    }
    assert_eq!(
        rejected(fixture.close(999, json!({"estado": "terminado"}))),
        "asignación 999 inexistente"
    );
    assert_eq!(
        rejected(fixture.history.update_assignment_pid(id, 0)),
        "pid: debe ser un entero positivo"
    );
    assert_eq!(
        rejected(fixture.history.update_assignment_pid(999, 1)),
        "asignación 999 inexistente"
    );

    let evaluation = |extra: Value| {
        let mut evaluation = json!({
            "asignacion_id": id, "fuente": "usuario", "confianza": 1, "resultado": "exito"
        });
        evaluation.as_object_mut().unwrap().extend(data(extra));
        data(evaluation)
    };
    let cases = [
        (
            json!({"fuente": "otra"}),
            "evaluacion.fuente: una de 'usuario', 'objetiva', 'revision', 'orquestador'",
        ),
        (
            json!({"resultado": "bien"}),
            "evaluacion.resultado: uno de 'exito', 'parcial', 'fallo'",
        ),
        (
            json!({"confianza": null}),
            "evaluacion.confianza es obligatoria (0-1)",
        ),
        (json!({"confianza": 1.5}), "confianza: número entre 0 y 1"),
        (json!({"calidad": true}), "calidad: número entre 0 y 1"),
        (json!({"asignacion_id": 999}), "asignación 999 inexistente"),
        (
            json!({"notas": "n".repeat(501)}),
            "notas: máximo 500 caracteres; guarda el detalle en el scratchpad",
        ),
    ];
    for (extra, expected) in cases {
        assert_eq!(
            rejected(fixture.history.record_evaluation(&evaluation(extra), None)),
            expected
        );
    }
    let mut without_id = evaluation(json!({}));
    without_id.remove("asignacion_id");
    assert_eq!(
        fixture
            .history
            .record_evaluation(&without_id, None)
            .unwrap_err()
            .to_string(),
        "falta 'asignacion_id'"
    );
}

#[test]
fn explicit_close_updates_only_present_fields() {
    let mut fixture = Fixture::new();
    execution(&mut fixture, "E", "codex", "sol");
    fixture
        .task(json!({
            "ejecucion_id": "E", "id": "T", "rol": "implementacion",
            "categorias": ["testing"], "complejidad": 2, "criticidad": "baja"
        }))
        .unwrap();
    let id = launch(&mut fixture, "E", "codex", "gpt-6.1-sol").unwrap();
    fixture
        .close(
            id,
            json!({"estado": "timeout", "causa_fallo": "infraestructura", "codigo_salida": null,
                   "duracion_s": 12.5, "fin": "2026-12-02T18:00:00+00:00"}),
        )
        .unwrap();
    let select = "SELECT estado, fin, duracion_s, causa_fallo, codigo_salida, metricas, evidencias \
                  FROM asignaciones WHERE id=?";
    let snapshot = |fixture: &Fixture| {
        fixture
            .raw()
            .query_row(select, [id], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, Option<f64>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, Option<i64>>(4)?,
                    row.get::<_, Option<String>>(5)?,
                    row.get::<_, Option<String>>(6)?,
                ))
            })
            .unwrap()
    };
    fixture
        .close(
            id,
            json!({"estado": "timeout", "metricas": {"cuota": [{"observado": true, "nota": "ñ"}]},
                   "evidencias": ["informe.md"]}),
        )
        .unwrap();
    assert_eq!(
        snapshot(&fixture),
        (
            "timeout".to_owned(),
            Some("2026-12-02T18:00:00+00:00".to_owned()),
            Some(12.5),
            Some("infraestructura".to_owned()),
            None,
            Some(r#"{"cuota":[{"observado":true,"nota":"ñ"}]}"#.to_owned()),
            Some(r#"["informe.md"]"#.to_owned()),
        )
    );
    fixture
        .close(
            id,
            json!({"estado": "fallido", "causa_fallo": null, "codigo_salida": 3, "evidencias": null}),
        )
        .unwrap();
    let (state, finished, duration, cause, exit, metrics, evidences) = snapshot(&fixture);
    assert_eq!(
        (state.as_str(), cause, exit, evidences),
        ("fallido", None, Some(3), None)
    );
    assert_eq!(finished.as_deref(), Some("2026-12-02T18:00:00+00:00"));
    assert_eq!(duration, Some(12.5));
    assert!(metrics.is_some());

    let open = launch(&mut fixture, "E", "codex", "gpt-6.1-sol").unwrap();
    fixture.close(open, json!({"estado": "cancelado"})).unwrap();
    assert!(column(&fixture, "SELECT fin FROM asignaciones WHERE id=?", open).is_string());
}

#[test]
fn stored_json_uses_compact_utf8_encoding() {
    let mut fixture = Fixture::new();
    execution(&mut fixture, "E", "claude", "opus");
    let taxonomy = BTreeMap::from([("diseño".to_owned(), vec![json!("ñandú")])]);
    fixture
        .history
        .record_task(
            &data(json!({
                "ejecucion_id": "E", "id": "T", "rol": "implementacion",
                "categorias": ["diseño"], "subcategoria": "ñandú", "complejidad": 2, "criticidad": "baja"
            })),
            &taxonomy,
            CRITICALITIES,
        )
        .unwrap();
    let raw = fixture.raw();
    let categories: String = raw
        .query_row("SELECT categorias FROM tareas WHERE id='T'", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(categories, r#"["diseño"]"#);

    let reason = format!("{}ñ", "m".repeat(700));
    let selection = fixture
        .history
        .record_selection(
            "E",
            &"T".into(),
            &data(json!({
                "accion": "delegar", "elegido": {"proveedor": "claude", "modelo": "claude-opus-5-5"},
                "exploracion": true, "confianza": "alta", "motivo": reason,
                "candidatos": [{"ref": "claude/ñ", "clase": 0, "media": 0.5, "lcb": 0.25,
                                "n_eff": 1.0, "excluido": null, "extra": 1}]
            })),
        )
        .unwrap();
    let (candidates, stored_reason, exploration): (String, String, i64) = raw
        .query_row(
            "SELECT candidatos, motivo, exploracion FROM selecciones WHERE id=?",
            [selection],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        candidates,
        r#"[{"ref":"claude/ñ","clase":0,"media":0.5,"lcb":0.25,"n_eff":1.0,"excluido":null}]"#
    );
    assert_eq!(stored_reason, "m".repeat(600));
    assert_eq!(exploration, 1);
    let selections = fixture.history.execution_selections("E").unwrap();
    assert_eq!(selections[0]["id"], selection);
}

#[test]
fn queries_keep_their_row_shapes() {
    let mut fixture = Fixture::new();
    let ids = fixture.seed("E-hist", 2);
    let selection = fixture.history.record_selection(
        "E-hist",
        &"S".into(),
        &data(json!({"motivo": "Calidad demostrada"})),
    );
    assert!(selection.is_err());
    fixture
        .task(json!({
            "ejecucion_id": "E-hist", "id": "S", "rol": "revision",
            "categorias": ["revision"], "complejidad": 1, "criticidad": "media"
        }))
        .unwrap();
    let selection = fixture
        .history
        .record_selection(
            "E-hist",
            &"S".into(),
            &data(json!({"motivo": "Calidad demostrada"})),
        )
        .unwrap();
    let open = fixture
        .history
        .record_assignment(&data(json!({
            "ejecucion_id": "E-hist", "tarea_id": "S", "proveedor": "kimi", "modelo": "k3.1-pro",
            "adaptador": "kimi-cli", "seleccion_id": selection, "pid": 4242, "esfuerzo": "high"
        })))
        .unwrap();

    let history = fixture.history.history(20, None).unwrap();
    let keys: Vec<&str> = history[0].keys().map(String::as_str).collect();
    assert_eq!(
        keys,
        [
            "id",
            "ejecucion_id",
            "tarea_id",
            "intento",
            "proveedor",
            "modelo",
            "version_modelo",
            "esfuerzo",
            "estado",
            "causa_fallo",
            "exploracion",
            "pid",
            "motivo",
            "confianza",
            "evaluaciones"
        ]
    );
    assert_eq!(history[0]["id"], open);
    assert_eq!(history[0]["motivo"], "Calidad demostrada");
    assert_eq!(history.last().unwrap()["evaluaciones"], "objetiva:exito");
    assert_eq!(fixture.history.history(1, None).unwrap().len(), 1);

    let detail = fixture.history.in_flight_detail(None).unwrap();
    let keys: Vec<&str> = detail[0].keys().map(String::as_str).collect();
    assert_eq!(
        keys,
        [
            "id",
            "ejecucion_id",
            "tarea_id",
            "proveedor",
            "modelo",
            "pid",
            "inicio"
        ]
    );

    assert!(
        fixture
            .history
            .assignment_identity(ids[0])
            .unwrap()
            .is_some()
    );
    assert!(fixture.history.assignment_identity(999).unwrap().is_none());

    let samples = fixture
        .history
        .assignments_with_evaluations(Some("codex"), Some(""))
        .unwrap();
    assert_eq!(samples.len(), 2);
    assert_eq!(samples[0]["categorias"], json!(["testing"]));
    assert_eq!(samples[0]["metricas"], Value::Null);
    assert_eq!(samples[0]["evaluaciones"][0]["fuente"], "objetiva");
    assert_eq!(samples[0]["evaluaciones"][0]["confianza"], 0.9);
    assert_eq!(samples[0]["duracion_s"], 600.0);
    assert!(
        fixture
            .history
            .assignments_with_evaluations(Some("kimi"), None)
            .unwrap()
            .is_empty()
    );

    fixture.history.ban_model("kimi", "k3", "", None).unwrap();
    let registered = fixture.history.registered_models().unwrap();
    let rows: Vec<Value> = registered
        .iter()
        .map(|row| serde_json::to_value(row).unwrap())
        .collect();
    assert_eq!(
        rows[0],
        json!({"proveedor": "kimi", "modelo": "k3", "version_modelo": "", "estado": "baneado",
               "fecha": rows[0]["fecha"], "motivo": "baneado permanentemente por el usuario",
               "origen": "autorizacion"})
    );
    assert_eq!(
        rows[1],
        json!({"proveedor": "codex", "modelo": "gpt-6.1-sol", "version_modelo": "6.1", "estado": "usado",
               "fecha": SEED_DATE, "motivo": "2 asignación(es) en histórico", "origen": "asignaciones"})
    );
    assert_eq!(rows[2]["modelo"], "k3.1-pro");
    let states = fixture.history.model_states().unwrap();
    assert_eq!(states.authorized.len(), 2);
    assert_eq!(
        states.banned.values().collect::<Vec<_>>(),
        ["baneado permanentemente por el usuario"]
    );
}

#[cfg(windows)]
#[test]
fn a_file_prefix_is_opened_as_a_literal_path_and_not_as_an_sqlite_uri() {
    let dir = tempfile::tempdir_in(".").unwrap();
    let name = dir.path().file_name().unwrap().to_str().unwrap();
    let path = PathBuf::from(format!("file:x/../{name}/h.sqlite3#literal"));
    drop(History::open(&path).unwrap());
    assert!(dir.path().join("h.sqlite3#literal").exists());
    assert!(!dir.path().join("h.sqlite3").exists());
}

#[test]
fn a_relative_history_is_read_from_the_working_directory() {
    let dir = tempfile::tempdir_in(".").unwrap();
    let mut history = History::open(&dir.path().join("h.sqlite3")).unwrap();
    seed(&mut history, &policy(), "E", 1);
    drop(history);
    let name = dir.path().file_name().unwrap();
    let relative = Path::new(name).join("h.sqlite3");
    let read = History::open_read(&relative).unwrap().unwrap();
    assert_eq!(read.history(10, None).unwrap().len(), 1);
}

#[cfg(windows)]
#[test]
fn only_a_confirmed_absence_reads_as_an_empty_history() {
    let dir = TempDir::new().unwrap();
    let absent = dir.path().join("h.sqlite3");
    assert!(History::open_read(&absent).unwrap().is_none());
    let unverifiable = dir.path().join("h?.sqlite3");
    assert!(matches!(
        History::open_read(&unverifiable),
        Err(HistoryError::Io(_))
    ));
}

#[test]
fn a_rejected_selection_leaves_its_task_unrecorded() {
    let mut fixture = Fixture::new();
    execution(&mut fixture, "E", "claude", "opus");
    let task = data(json!({
        "ejecucion_id": "E", "id": "T", "rol": "implementacion",
        "categorias": ["testing"], "complejidad": 2, "criticidad": "baja"
    }));
    let taxonomy = fixture.policy.taxonomy.clone();
    let secret = data(json!({"motivo": format!("clave sk-{}", "a".repeat(30))}));
    rejected(
        fixture
            .history
            .record_task_selection(&task, &taxonomy, "E", &secret, true),
    );
    let count = |fixture: &Fixture, table: &str| -> i64 {
        fixture
            .raw()
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .unwrap()
    };
    assert_eq!(
        (count(&fixture, "tareas"), count(&fixture, "selecciones")),
        (0, 0)
    );

    let reason = data(json!({"motivo": "m".repeat(700)}));
    let selection = fixture
        .history
        .record_task_selection(&task, &taxonomy, "E", &reason, true)
        .unwrap();
    let stored: String = fixture
        .raw()
        .query_row(
            "SELECT motivo FROM selecciones WHERE id=? AND tarea_id='T'",
            [selection],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(stored, "m".repeat(600));
    assert_eq!(count(&fixture, "tareas"), 1);
}

#[test]
fn a_ban_committed_while_waiting_to_write_is_honoured() {
    let mut fixture = Fixture::new();
    execution(&mut fixture, "E", "claude", "opus");
    fixture
        .task(json!({
            "ejecucion_id": "E", "id": "T", "rol": "implementacion",
            "categorias": ["testing"], "complejidad": 2, "criticidad": "baja"
        }))
        .unwrap();
    type Write = fn(&mut History) -> Result<(), HistoryError>;
    let writes: [Write; 2] = [
        |history| {
            history
                .record_assignment(&data(json!({
                    "ejecucion_id": "E", "tarea_id": "T", "proveedor": "codex",
                    "modelo": "gpt-6.1-sol", "adaptador": "codex-cli"
                })))
                .map(drop)
        },
        |history| {
            history
                .authorize_model("codex", "gpt-6.1-sol", "", None, false)
                .map(drop)
        },
    ];
    for write in writes {
        let raw = fixture.raw();
        raw.execute_batch(
            "DELETE FROM autorizaciones_modelos; BEGIN IMMEDIATE; \
             INSERT INTO autorizaciones_modelos VALUES ('codex', 'gpt-6.1-sol', '', 'baneado', 'hoy', 'veto');",
        )
        .unwrap();
        let mut history = History::open(&fixture.path).unwrap();
        let waiting = thread::spawn(move || write(&mut history));
        thread::sleep(std::time::Duration::from_millis(300));
        raw.execute_batch("COMMIT").unwrap();
        let message = rejected(waiting.join().unwrap());
        assert!(message.contains("está baneado por el usuario"), "{message}");
        let state: String = raw
            .query_row("SELECT estado FROM autorizaciones_modelos", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(state, "baneado");
    }
}

#[test]
fn execution_explorations_follow_the_stored_selection_flags() {
    let mut fixture = Fixture::new();
    execution(&mut fixture, "E", "claude", "opus");
    fixture
        .task(json!({
            "ejecucion_id": "E", "id": "T", "rol": "implementacion",
            "categorias": ["testing"], "complejidad": 2, "criticidad": "baja"
        }))
        .unwrap();
    for exploration in [json!(true), json!(false), json!(1), json!(null)] {
        fixture
            .history
            .record_selection("E", &"T".into(), &data(json!({"exploracion": exploration})))
            .unwrap();
    }
    fixture
        .raw()
        .execute_batch(
            "INSERT INTO selecciones (ejecucion_id, tarea_id, fecha, exploracion) VALUES \
             ('E', 'T', 'hoy', 2.5), ('E', 'T', 'hoy', 'sí'), ('E', 'T', 'hoy', -3)",
        )
        .unwrap();
    let expected: Vec<bool> = fixture
        .history
        .execution_selections("E")
        .unwrap()
        .iter()
        .map(|row| row["exploracion"].as_i64().is_some_and(|flag| flag != 0))
        .collect();
    assert_eq!(expected, [true, false, false, false, false, false, true]);
    assert_eq!(
        fixture.history.execution_explorations("E").unwrap(),
        expected
    );
    assert!(
        fixture
            .history
            .execution_explorations("otra")
            .unwrap()
            .is_empty()
    );
}

#[test]
fn escaped_and_unescaped_stored_categories_read_alike() {
    let mut fixture = Fixture::new();
    let ids = fixture.seed("E", 2);
    let raw = fixture.raw();
    for (id, stored) in ids.iter().zip([r#"["dise\u00f1o"]"#, r#"["diseño"]"#]) {
        raw.execute(
            "UPDATE tareas SET categorias=? WHERE id=(SELECT tarea_id FROM asignaciones WHERE id=?)",
            (stored, id),
        )
        .unwrap();
    }
    let samples = fixture
        .history
        .assignments_with_evaluations(None, None)
        .unwrap();
    assert_eq!(samples.len(), 2);
    for sample in samples {
        assert_eq!(sample["categorias"], json!(["diseño"]));
    }
}

#[test]
fn a_failed_statement_rolls_back_the_whole_write() {
    let mut fixture = Fixture::new();
    execution(&mut fixture, "E", "claude", "opus");
    let raw = fixture.raw();
    raw.execute_batch(
        "CREATE TRIGGER rechaza_tarea AFTER INSERT ON tareas BEGIN \
         UPDATE ejecuciones SET estado='sin-confirmar'; SELECT RAISE(FAIL, 'fixture-write'); END",
    )
    .unwrap();
    let state = || -> String {
        raw.query_row("SELECT estado FROM ejecuciones WHERE id='E'", [], |row| {
            row.get(0)
        })
        .unwrap()
    };
    let before = state();
    let error = fixture
        .task(json!({
            "ejecucion_id": "E", "id": "T", "rol": "implementacion",
            "categorias": ["testing"], "complejidad": 2, "criticidad": "baja"
        }))
        .unwrap_err();
    assert!(error.to_string().contains("fixture-write"), "{error}");
    assert_eq!(state(), before);
    let tasks: i64 = raw
        .query_row("SELECT COUNT(*) FROM tareas", [], |row| row.get(0))
        .unwrap();
    assert_eq!(tasks, 0);
}

#[test]
fn an_unconfigured_adapter_is_recorded_as_given() {
    let mut fixture = Fixture::new();
    execution(&mut fixture, "E", "claude", "opus");
    fixture
        .task(json!({
            "ejecucion_id": "E", "id": "T", "rol": "implementacion",
            "categorias": ["testing"], "complejidad": 2, "criticidad": "baja"
        }))
        .unwrap();
    let id = fixture
        .history
        .record_assignment(&data(json!({
            "ejecucion_id": "E", "tarea_id": "T", "proveedor": "sim", "modelo": "a",
            "adaptador": "otro"
        })))
        .unwrap();
    assert_eq!(
        column(
            &fixture,
            "SELECT adaptador FROM asignaciones WHERE id=?",
            id
        ),
        "otro"
    );
}

fn assignment_count(fixture: &Fixture) -> i64 {
    fixture
        .raw()
        .query_row("SELECT COUNT(*) FROM asignaciones", [], |row| row.get(0))
        .unwrap()
}

#[test]
fn numeric_assignment_version_cannot_skip_version_ban() {
    let mut fixture = Fixture::new();
    execution(&mut fixture, "E", "claude", "opus");
    fixture
        .task(json!({
            "ejecucion_id": "E", "id": "T", "rol": "implementacion",
            "categorias": ["testing"], "complejidad": 2, "criticidad": "baja"
        }))
        .unwrap();
    fixture
        .history
        .ban_model("sim", "a", "1", Some("versión 1 no"))
        .unwrap();
    let assignment = |version: Value| {
        data(json!({
            "ejecucion_id": "E", "tarea_id": "T", "proveedor": "sim", "modelo": "a",
            "version_modelo": version, "adaptador": "simulado"
        }))
    };
    for invalid in [
        json!(1),
        json!(1.0),
        json!(true),
        json!(["1"]),
        json!({"v": "1"}),
    ] {
        let message = rejected(
            fixture
                .history
                .record_assignment(&assignment(invalid.clone())),
        );
        assert!(
            message.starts_with("asignacion.version_modelo: tipo no válido ("),
            "{invalid}: {message}"
        );
        assert!(message.ends_with("), se esperaba una cadena"), "{message}");
    }
    assert_eq!(
        rejected(fixture.history.record_assignment(&assignment(json!("1")))),
        "sim/a está baneado por el usuario: versión 1 no"
    );
    assert_eq!(assignment_count(&fixture), 0);
    let allowed = fixture
        .history
        .record_assignment(&assignment(json!("2")))
        .unwrap();
    assert_eq!(
        column(
            &fixture,
            "SELECT version_modelo FROM asignaciones WHERE id=?",
            allowed
        ),
        "2"
    );
}

#[test]
fn assignment_exploration_must_be_a_boolean() {
    let mut fixture = Fixture::new();
    execution(&mut fixture, "E", "claude", "opus");
    fixture
        .task(json!({
            "ejecucion_id": "E", "id": "T", "rol": "implementacion",
            "categorias": ["testing"], "complejidad": 2, "criticidad": "baja"
        }))
        .unwrap();
    let assignment = |exploration: Option<Value>| {
        let mut row = data(json!({
            "ejecucion_id": "E", "tarea_id": "T", "proveedor": "sim", "modelo": "a",
            "adaptador": "simulado"
        }));
        if let Some(exploration) = exploration {
            row.insert("exploracion".into(), exploration);
        }
        row
    };
    for (invalid, type_name) in [
        (json!(1), "número"),
        (json!("true"), "cadena"),
        (json!([true]), "lista"),
    ] {
        assert_eq!(
            rejected(
                fixture
                    .history
                    .record_assignment(&assignment(Some(invalid)))
            ),
            format!(
                "asignacion.exploracion: tipo no válido ({type_name}), se esperaba un booleano"
            )
        );
    }
    assert_eq!(assignment_count(&fixture), 0);
    for (exploration, stored) in [
        (Some(json!(true)), 1),
        (Some(json!(false)), 0),
        (Some(json!(null)), 0),
        (None, 0),
    ] {
        let id = fixture
            .history
            .record_assignment(&assignment(exploration))
            .unwrap();
        assert_eq!(
            column(
                &fixture,
                "SELECT exploracion FROM asignaciones WHERE id=?",
                id
            ),
            stored
        );
    }
}

#[test]
fn execution_mode_is_validated_and_kept_once_registered() {
    let mut fixture = Fixture::new();
    let record = |history: &mut History, mode: Value| {
        history.record_execution(&data(json!({
            "id": "N1", "orquestador_proveedor": "claude", "orquestador_modelo": "x", "modo": mode
        })))
    };
    for invalid in [json!("dia"), json!(1), json!(["noche"]), json!("")] {
        assert_eq!(
            rejected(record(&mut fixture.history, invalid)),
            "ejecucion.modo: uno de 'normal', 'noche'"
        );
    }
    assert_eq!(fixture.history.execution_mode("N1").unwrap(), None);
    record(&mut fixture.history, json!("noche")).unwrap();
    assert_eq!(
        fixture.history.execution_mode("N1").unwrap(),
        Some(ExecutionMode::Night)
    );
    assert_eq!(
        rejected(record(&mut fixture.history, json!("normal"))),
        "la ejecución N1 ya existe con modo noche"
    );
    record(&mut fixture.history, json!("noche")).unwrap();
    record(&mut fixture.history, Value::Null).unwrap();
    assert_eq!(
        fixture.history.execution_mode("N1").unwrap(),
        Some(ExecutionMode::Night)
    );
    execution(&mut fixture, "N2", "claude", "x");
    assert_eq!(
        fixture.history.execution_mode("N2").unwrap(),
        Some(ExecutionMode::Normal)
    );
}

#[test]
fn a_tampered_execution_mode_is_never_interpreted() {
    let mut fixture = Fixture::new();
    execution(&mut fixture, "N1", "claude", "x");
    let raw = fixture.raw();
    raw.pragma_update(None, "ignore_check_constraints", "ON")
        .unwrap();
    raw.execute("UPDATE ejecuciones SET modo='dia' WHERE id='N1'", [])
        .unwrap();
    drop(raw);
    let expected = "la ejecución N1 tiene un modo no válido en el histórico: dia";
    assert_eq!(rejected(fixture.history.execution_mode("N1")), expected);
    assert_eq!(
        rejected(fixture.history.record_execution(&data(json!({
            "id": "N1", "orquestador_proveedor": "claude", "orquestador_modelo": "x", "modo": "noche"
        })))),
        expected
    );
}

#[test]
fn model_states_can_leave_out_one_assignment() {
    let mut fixture = Fixture::new();
    let ids = fixture.seed("E1", 1);
    let key = ModelKey {
        provider: "codex".into(),
        model: "gpt-6.1-sol".into(),
        version: "6.1".into(),
    };
    assert!(
        fixture
            .history
            .model_states()
            .unwrap()
            .authorized
            .contains(&key)
    );
    assert!(
        !fixture
            .history
            .model_states_without(Some(ids[0]))
            .unwrap()
            .authorized
            .contains(&key)
    );
}

fn awake_request<'a>(
    root: &'a DataRoot,
    path: &'a Path,
    execution: &'a str,
    max: Duration,
) -> AwakeRequest<'a> {
    AwakeRequest {
        root,
        history: path,
        execution,
        max,
        poll: Duration::from_millis(20),
    }
}

fn outside_root(fixture: &Fixture) -> DataRoot {
    DataRoot::resolve(&PathEnv {
        data_dir: Some(fixture.dir.path().join("datos").into()),
        local_data: None,
    })
    .unwrap()
}

#[test]
fn awake_rejects_an_unknown_execution_and_ends_at_once_when_not_running() {
    let mut fixture = Fixture::new();
    let root = outside_root(&fixture);
    let missing = stay_awake(&awake_request(&root, &fixture.path, "X", Duration::MAX));
    assert!(
        matches!(&missing, Err(CommandError::Rejected(message)) if message == "no existe la ejecución X"),
        "{missing:?}"
    );
    execution(&mut fixture, "E1", "claude", "x");
    fixture
        .history
        .finish_execution(&data(json!({"id": "E1"})))
        .unwrap();
    let outcome = stay_awake(&awake_request(&root, &fixture.path, "E1", Duration::MAX)).unwrap();
    assert_eq!(
        serde_json::to_string(&outcome).unwrap(),
        r#"{"ejecucion":"E1","motivo":"fin_ejecucion","despierto_s":0}"#
    );
}

#[test]
fn awake_ends_when_the_execution_finishes() {
    let mut fixture = Fixture::new();
    let root = outside_root(&fixture);
    execution(&mut fixture, "E1", "claude", "x");
    let started = Instant::now();
    let outcome = thread::scope(|scope| {
        let path = &fixture.path;
        scope.spawn(move || {
            thread::sleep(Duration::from_millis(300));
            History::open(path)
                .unwrap()
                .finish_execution(&data(json!({"id": "E1"})))
                .unwrap();
        });
        stay_awake(&awake_request(&root, path, "E1", Duration::from_secs(60))).unwrap()
    });
    assert_eq!(outcome.end, AwakeEnd::ExecutionEnd);
    assert!(started.elapsed() < Duration::from_secs(10));
    assert!(!fixture.dir.path().join("datos").exists());
}

#[test]
fn awake_ends_at_the_maximum_while_the_execution_runs() {
    let mut fixture = Fixture::new();
    let root = outside_root(&fixture);
    execution(&mut fixture, "E1", "claude", "x");
    let started = Instant::now();
    let outcome = stay_awake(&awake_request(
        &root,
        &fixture.path,
        "E1",
        Duration::from_millis(200),
    ))
    .unwrap();
    assert_eq!(outcome.end, AwakeEnd::MaxHours);
    assert!(started.elapsed() >= Duration::from_millis(200));
    assert!(started.elapsed() < Duration::from_secs(10));
    assert_eq!(
        fixture.history.execution_state("E1").unwrap().as_deref(),
        Some("en_curso")
    );
}

#[test]
fn close_by_task_caps_duration_to_elapsed_since_start_and_close_by_id_keeps_it() {
    use chrono::{Duration as ChronoDuration, Utc};
    use orq_core::time::utc_seconds;

    let mut fixture = Fixture::new();
    execution(&mut fixture, "E-cap", "claude", "claude-opus-5-5");
    for task_id in [
        "T-big", "T-small", "T-future", "T-bad", "T-id", "T-none", "T-text",
    ] {
        fixture
            .task(json!({
                "ejecucion_id": "E-cap",
                "id": task_id,
                "rol": "implementacion",
                "categorias": ["testing"],
                "complejidad": 3,
                "criticidad": "media"
            }))
            .unwrap();
    }

    let ten_s_ago = utc_seconds(Utc::now() - ChronoDuration::seconds(10));
    let two_h_ago = utc_seconds(Utc::now() - ChronoDuration::hours(2));
    let in_future = utc_seconds(Utc::now() + ChronoDuration::hours(1));

    let record = |fixture: &mut Fixture, task_id: &str, started: &str| {
        fixture
            .history
            .record_assignment(&data(json!({
                "ejecucion_id": "E-cap",
                "tarea_id": task_id,
                "proveedor": "claude",
                "modelo": "claude-opus-5-5",
                "adaptador": "claude-subagent",
                "inicio": started
            })))
            .unwrap()
    };

    let big_id = record(&mut fixture, "T-big", &ten_s_ago);
    let small_id = record(&mut fixture, "T-small", &two_h_ago);
    let future_id = record(&mut fixture, "T-future", &in_future);
    let bad_id = record(&mut fixture, "T-bad", "fecha-ilegible");
    let by_id = record(&mut fixture, "T-id", &ten_s_ago);
    let none_id = record(&mut fixture, "T-none", &ten_s_ago);
    let text_id = record(&mut fixture, "T-text", &ten_s_ago);

    let all_causes = causes(&fixture.policy);
    fixture
        .history
        .record_close(
            &data(json!({
                "tarea_id": "T-big",
                "proveedor": "claude",
                "estado": "terminado",
                "duracion_s": 5000.0
            })),
            &all_causes,
        )
        .unwrap();
    fixture
        .history
        .record_close(
            &data(json!({
                "tarea_id": "T-small",
                "proveedor": "claude",
                "estado": "terminado",
                "duracion_s": 12.3
            })),
            &all_causes,
        )
        .unwrap();
    fixture
        .history
        .record_close(
            &data(json!({
                "tarea_id": "T-future",
                "proveedor": "claude",
                "estado": "terminado",
                "duracion_s": 50.0
            })),
            &all_causes,
        )
        .unwrap();
    fixture
        .history
        .record_close(
            &data(json!({
                "tarea_id": "T-bad",
                "proveedor": "claude",
                "estado": "terminado",
                "duracion_s": 999.5
            })),
            &all_causes,
        )
        .unwrap();
    fixture
        .history
        .record_close(
            &data(json!({
                "asignacion_id": by_id,
                "estado": "terminado",
                "duracion_s": 5000.0
            })),
            &all_causes,
        )
        .unwrap();
    fixture
        .history
        .record_close(
            &data(json!({
                "tarea_id": "T-none",
                "proveedor": "claude",
                "estado": "terminado"
            })),
            &all_causes,
        )
        .unwrap();
    fixture
        .history
        .record_close(
            &data(json!({
                "tarea_id": "T-text",
                "proveedor": "claude",
                "estado": "terminado",
                "duracion_s": "no-numero"
            })),
            &all_causes,
        )
        .unwrap();

    let duration = |id: i64| -> Option<f64> {
        fixture
            .raw()
            .query_row(
                "SELECT duracion_s FROM asignaciones WHERE id=?",
                [id],
                |row| row.get(0),
            )
            .unwrap()
    };

    let capped = duration(big_id).unwrap();
    assert!((9.0..=30.0).contains(&capped), "{capped}");
    assert_eq!(duration(small_id), Some(12.3));
    assert_eq!(duration(future_id), Some(0.0));
    assert_eq!(duration(bad_id), Some(999.5));
    assert_eq!(duration(by_id), Some(5000.0));
    assert_eq!(duration(none_id), None);
    assert_eq!(
        column(
            &fixture,
            "SELECT duracion_s FROM asignaciones WHERE id=?",
            text_id
        ),
        json!("no-numero")
    );
}

#[test]
fn canonical_pause_reclose_by_id_preserves_prior_duration_fin_exit_code_and_tokens() {
    let mut fixture = Fixture::new();
    let id = fixture.seed("E-reclose", 1)[0];
    let all_causes = causes(&fixture.policy);
    fixture
        .history
        .record_close(
            &data(json!({
                "asignacion_id": id,
                "estado": "terminado",
                "fin": "2026-12-20T10:10:00+00:00",
                "duracion_s": 420.5,
                "codigo_salida": 0,
                "tokens": {"entrada": 100, "salida": 50, "total": 150}
            })),
            &all_causes,
        )
        .unwrap();
    fixture
        .history
        .record_close(
            &data(json!({
                "asignacion_id": id,
                "estado": "cancelado",
                "causa_fallo": "infraestructura",
                "aviso": "pausa"
            })),
            &all_causes,
        )
        .unwrap();

    struct ClosedRow {
        state: String,
        cause: Option<String>,
        fin: Option<String>,
        duration: Option<f64>,
        code: Option<i64>,
        metrics: Option<String>,
    }
    let row = fixture
        .raw()
        .query_row(
            "SELECT estado, causa_fallo, fin, duracion_s, codigo_salida, metricas \
             FROM asignaciones WHERE id=?",
            [id],
            |row| {
                Ok(ClosedRow {
                    state: row.get(0)?,
                    cause: row.get(1)?,
                    fin: row.get(2)?,
                    duration: row.get(3)?,
                    code: row.get(4)?,
                    metrics: row.get(5)?,
                })
            },
        )
        .unwrap();
    assert_eq!(row.state, "cancelado");
    assert_eq!(row.cause.as_deref(), Some("infraestructura"));
    assert_eq!(row.fin.as_deref(), Some("2026-12-20T10:10:00+00:00"));
    assert_eq!(row.duration, Some(420.5));
    assert_eq!(row.code, Some(0));
    let metrics: Value = serde_json::from_str(&row.metrics.unwrap()).unwrap();
    assert_eq!(metrics["aviso"], "pausa");
    assert_eq!(metrics["tokens"]["total"], 150);
}
