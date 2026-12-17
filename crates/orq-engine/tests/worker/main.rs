#![cfg(windows)]

mod fixture;

use std::env;
use std::fs::{self, File};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use chrono::{DateTime, TimeDelta};

use orq_core::config::{CRITICALITIES, Integration, Policy};
use orq_core::event::{EventBody, Message, Speaker};
use orq_core::projection::WorkerRole;
use orq_core::provider::{
    IntegrationDescriptor, IntegrationKind, ProviderDescriptor, ProviderFeature,
};
use orq_engine::providers::{
    AdapterError, Availability, Brief, CommandOutput, CommandRequest, CommandRunner, LaunchRequest,
    LaunchSpec, NativeSpec, ObservedEvent, ObservedRun, ProbeRequest, ProcessSession, ProcessSpec,
    ProviderAdapter, ProviderIo, ProviderResource, RecordPayload, Registry, SessionMetadata,
    SessionRequest, StdinKind, TranscriptContext, TranscriptLocation, TranscriptRecord,
    TranscriptSource, WorkerExit, WorkerOutcome, quota_reset,
};
use orq_engine::store::config::{ConfigStoreError, DEFAULT_POLICY, DEFAULT_PROVIDERS};
use orq_engine::store::history::History;
use orq_engine::store::paths::{DataFiles, DataRoot, PathEnv};
use orq_engine::store::portable::replace;
use orq_engine::supervisor::process::pid_is_alive;
use orq_engine::supervisor::worker::{
    Assignment, LaunchError, LaunchOutcome, WorkerLaunch, cancel, close_unstarted, launch,
};
use regex::Regex;
use serde_json::{Map, Value, json};
use tempfile::TempDir;

const WAIT: Duration = Duration::from_secs(15);
const VOLATILE: [&str; 4] = ["inicio", "fin", "pid", "duracion_s"];
const RESOURCE: &[u8] = "---\r\ntools: [Read, Glob]\r\n---\r\nñ\n".as_bytes();
const PROGRESS_PREFIX: &str = "TEXTO=";

struct TestAdapter {
    resource: Option<PathBuf>,
}

const CLI: IntegrationDescriptor = IntegrationDescriptor {
    id: "prueba-cli",
    kind: IntegrationKind::Cli,
    verified: true,
    executables: &["fixture"],
    features: &[
        ProviderFeature::SessionMetadata,
        ProviderFeature::ResultClassification,
        ProviderFeature::FinalReport,
    ],
    quota_source: None,
    brief_by_file: false,
};

static DESCRIPTOR: ProviderDescriptor = ProviderDescriptor {
    id: "prueba",
    name: "Prueba",
    color: "#3B6C75",
    icon: "◇",
    integrations: &[
        CLI,
        IntegrationDescriptor {
            id: "prueba-archivo",
            brief_by_file: true,
            ..CLI
        },
        IntegrationDescriptor {
            id: "prueba-nativa",
            kind: IntegrationKind::Nativo,
            executables: &[],
            ..CLI
        },
    ],
};

static ADAPTERS: [&dyn ProviderAdapter; 1] = [&TestAdapter { resource: None }];
static REGISTRY: Registry<'static> = Registry::new(&ADAPTERS);

impl ProviderAdapter for TestAdapter {
    fn descriptor(&self) -> &'static ProviderDescriptor {
        &DESCRIPTOR
    }

    fn probe(
        &self,
        _integration: &Integration,
        _request: &ProbeRequest,
        _io: &ProviderIo,
    ) -> Result<Availability, AdapterError> {
        Err(AdapterError::Unsupported)
    }

    fn command(
        &self,
        integration: &Integration,
        request: &LaunchRequest,
        _io: &ProviderIo,
    ) -> Result<LaunchSpec, AdapterError> {
        if integration.tipo == IntegrationKind::Nativo {
            return Ok(LaunchSpec::Native(NativeSpec {
                tool: "Agent".into(),
                model: request.model.clone(),
                effort: request.effort.clone(),
                note: "nativo".into(),
            }));
        }
        let brief_by_file = integration.adaptador == "prueba-archivo";
        let mut env = vec![
            (fixture::MODE.into(), "trabajador".into()),
            (fixture::MODEL.into(), request.model.clone()),
        ];
        env.extend(
            request
                .report
                .iter()
                .map(|report| (fixture::REPORT.into(), text(report))),
        );
        env.extend(
            request
                .brief_ref
                .iter()
                .map(|brief| (fixture::BRIEF_REF.into(), text(brief))),
        );
        let executable = if request.model == "ausente" {
            "orq-a7-ausente".into()
        } else {
            text(&env::current_exe().unwrap())
        };
        Ok(LaunchSpec::Process(ProcessSpec {
            executable,
            args: fixture::ARGS.map(String::from).to_vec(),
            env,
            stdin: if brief_by_file {
                StdinKind::Empty
            } else {
                StdinKind::Brief
            },
            brief_by_file,
            resources: self
                .resource
                .iter()
                .map(|relative| ProviderResource {
                    path: request.resources_dir.join(relative),
                    bytes: RESOURCE,
                })
                .collect(),
        }))
    }

    fn input(&self, launch: &LaunchSpec, brief: &str) -> Result<Vec<u8>, AdapterError> {
        match launch {
            LaunchSpec::Process(spec) if spec.stdin == StdinKind::Empty => Ok(Vec::new()),
            _ => Ok(brief.as_bytes().to_vec()),
        }
    }

    fn metadata(
        &self,
        run: &ObservedRun,
        io: &ProviderIo,
    ) -> Result<Option<SessionMetadata>, AdapterError> {
        let stdout = String::from_utf8(io.files.read(&run.stdout, 1 << 20)?).unwrap();
        if stdout.lines().any(|line| line == "FALLA_METADATOS") {
            return Err(AdapterError::Unavailable("metadatos ilegibles".into()));
        }
        let mut metadata = Map::new();
        for (key, prefix) in [("sesion", "SESION="), ("error", "ERROR=")] {
            if let Some(value) = stdout.lines().find_map(|line| line.strip_prefix(prefix)) {
                metadata.insert(key.into(), value.into());
            }
        }
        Ok((!metadata.is_empty()).then_some(SessionMetadata(metadata)))
    }

    fn classify_result(
        &self,
        _outcome: &WorkerOutcome,
        metadata: Option<&SessionMetadata>,
        report: Option<&str>,
    ) -> Option<WorkerOutcome> {
        let failed = |cause: &str| {
            Some(WorkerOutcome {
                state: WorkerExit::Fallido,
                cause: Some(cause.into()),
            })
        };
        match metadata?.0.get("error")?.as_str()? {
            error if error.starts_with("cuota") => failed("cuota"),
            "permisos" if report.is_none() => failed("permisos"),
            _ => None,
        }
    }

    fn final_report(
        &self,
        run: &ObservedRun,
        _io: &ProviderIo,
    ) -> Result<Option<String>, AdapterError> {
        let stdout = fs::read_to_string(&run.stdout).unwrap();
        Ok(stdout
            .lines()
            .filter_map(|line| line.strip_prefix("INFORME="))
            .next_back()
            .map(|report| format!("{report}\n")))
    }

    fn transcript_sources(
        &self,
        run: &ObservedRun,
        _io: &ProviderIo,
    ) -> Result<Vec<TranscriptSource>, AdapterError> {
        Ok(vec![TranscriptSource {
            identity: "stdout".into(),
            priority: 0,
            location: TranscriptLocation::OwnedLog(run.stdout.clone()),
        }])
    }

    fn normalize(
        &self,
        record: &TranscriptRecord,
        context: &mut TranscriptContext,
    ) -> Result<Vec<ObservedEvent>, AdapterError> {
        let RecordPayload::Text(line) = &record.payload else {
            return Ok(Vec::new());
        };
        Ok(line
            .strip_prefix(PROGRESS_PREFIX)
            .map(|text| ObservedEvent {
                dedup_key: text.into(),
                event: context.event(
                    record.offset.to_string(),
                    None,
                    EventBody::Message(Message {
                        speaker: Speaker::Assistant,
                        text: text.into(),
                        provisional: false,
                    }),
                ),
            })
            .into_iter()
            .collect())
    }
}

struct NoCommands;

impl CommandRunner for NoCommands {
    fn run(&self, _request: &CommandRequest) -> Result<CommandOutput, AdapterError> {
        Err(AdapterError::Unsupported)
    }

    fn spawn(&self, _request: &SessionRequest) -> Result<Box<dyn ProcessSession>, AdapterError> {
        Err(AdapterError::Unsupported)
    }
}

fn text(path: &Path) -> String {
    path.display().to_string()
}

fn integration(id: &str) -> Integration {
    let kind = if id == "prueba-nativa" {
        "nativo"
    } else {
        "cli"
    };
    let mut config =
        json!({"adaptador": id, "tipo": kind, "escritura": true, "solo_lectura": "no"});
    if kind == "cli" {
        config["ejecutable"] = "fixture".into();
    }
    serde_json::from_value(config).unwrap()
}

struct Case {
    dir: TempDir,
    root: DataRoot,
    project: PathBuf,
    scratch: PathBuf,
    io: ProviderIo,
}

impl Case {
    fn new() -> Self {
        let dir = TempDir::new().unwrap();
        let root = DataRoot::resolve(&PathEnv {
            data_dir: Some(dir.path().join("datos ñ").into_os_string()),
            ..PathEnv::default()
        })
        .unwrap();
        fs::create_dir_all(root.path()).unwrap();
        let project = dir.path().join("repo 漢字");
        let scratch = dir.path().join("scratch ñandú");
        fs::create_dir_all(&project).unwrap();
        fs::create_dir_all(&scratch).unwrap();
        Self {
            dir,
            root,
            project,
            scratch,
            io: ProviderIo::system(Arc::new(NoCommands)),
        }
    }

    fn brief(&self, name: &str, text: &str) -> PathBuf {
        let path = self.scratch.join(name);
        fs::write(&path, text).unwrap();
        path
    }

    fn meta(&self) -> PathBuf {
        self.scratch.join("meta.json")
    }

    fn report(&self) -> PathBuf {
        self.scratch.join("informe.md")
    }

    fn worker<'a>(&'a self, integration: &'a Integration, brief: &str) -> WorkerLaunch<'a> {
        WorkerLaunch {
            adapter: REGISTRY.find(&integration.adaptador).unwrap(),
            integration,
            io: &self.io,
            provider: "prueba",
            request: LaunchRequest {
                model: "modelo-1".into(),
                alias: None,
                effort: Some("high".into()),
                role: WorkerRole::Implementation,
                orchestrator: None,
                read_only: false,
                unsandboxed_authorized: false,
                project: self.project.clone(),
                scratch: Some(self.scratch.clone()),
                extra_dirs: Vec::new(),
                report: Some(self.report()),
                brief_ref: None,
                briefs: vec![Brief::File(self.brief("brief.md", brief))],
                resources_dir: self.root.resources(),
            },
            meta: self.meta(),
            timeout_s: 30,
            assignment: None,
            data_root: &self.root,
            progress: None,
        }
    }

    fn run(&self, brief: &str) -> LaunchOutcome {
        let integration = integration("prueba-cli");
        launch(self.worker(&integration, brief)).unwrap()
    }

    fn history(&self) -> PathBuf {
        self.dir.path().join("historico.sqlite3")
    }

    fn seed_assignment(&self) -> i64 {
        let policy = policy();
        let mut history = History::open(&self.history()).unwrap();
        history
            .record_execution(&data(json!({
                "id": "E1", "orquestador_proveedor": "claude", "orquestador_modelo": "x"
            })))
            .unwrap();
        history
            .record_task(
                &data(json!({
                    "ejecucion_id": "E1", "id": "T1", "rol": "implementacion",
                    "categorias": ["testing"], "complejidad": 3, "criticidad": "media"
                })),
                &policy.taxonomy,
                CRITICALITIES,
            )
            .unwrap();
        let selection = history
            .record_selection(
                "E1",
                &"T1".into(),
                &data(json!({
                    "elegido": {"proveedor": "prueba", "modelo": "modelo-1"},
                    "accion": "lanzar", "confianza": "alta",
                    "motivo": "Calidad demostrada", "candidatos": []
                })),
            )
            .unwrap();
        history
            .record_assignment(&data(json!({
                "ejecucion_id": "E1", "tarea_id": "T1", "proveedor": "prueba",
                "modelo": "modelo-1", "adaptador": "prueba-cli", "seleccion_id": selection
            })))
            .unwrap()
    }
}

fn policy() -> Policy {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("defaults/politica.json");
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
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

fn keys(meta: &Map<String, Value>) -> Vec<&str> {
    meta.keys().map(String::as_str).collect()
}

fn stable(meta: &Map<String, Value>) -> Map<String, Value> {
    let mut meta = meta.clone();
    for key in VOLATILE {
        meta.insert(key.into(), Value::Null);
    }
    meta
}

fn read_meta(path: &Path) -> Map<String, Value> {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

fn files(dir: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = walk(dir);
    found.sort();
    found
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir)
        .map(|entries| {
            entries
                .flat_map(|entry| {
                    let path = entry.unwrap().path();
                    if path.is_dir() {
                        let mut nested = walk(&path);
                        nested.push(path);
                        nested
                    } else {
                        vec![path]
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

fn wait_for(mut ready: impl FnMut() -> bool) {
    let until = Instant::now() + WAIT;
    while !ready() {
        assert!(Instant::now() < until, "timed out");
        thread::sleep(Duration::from_millis(25));
    }
}

fn wait_for_pid(meta: &Path) {
    wait_for(|| {
        fs::read(meta)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Map<String, Value>>(&bytes).ok())
            .is_some_and(|meta| meta.contains_key("pid"))
    });
}

#[test]
fn utf8_logs_and_exit_codes() {
    let case = Case::new();
    let outcome = case.run("Encargo: ñandú — 漢字\nSALIDA=0");
    assert!(outcome.completed());
    assert_eq!(
        (
            &outcome.meta["estado"],
            &outcome.meta["codigo_salida"],
            &outcome.meta["salida_existe"]
        ),
        (&json!("terminado"), &json!(0), &json!(true))
    );
    assert!(
        fs::read_to_string(case.report())
            .unwrap()
            .contains("ñandú — 漢字")
    );
    let stdout = fs::read_to_string(case.scratch.join("meta.stdout.log")).unwrap();
    assert!(stdout.contains("Encargo: ñandú — 漢字"), "{stdout}");
    assert!(
        stdout.contains(&format!("cwd: {}", case.project.display())),
        "{stdout}"
    );
    let stderr = fs::read_to_string(case.scratch.join("meta.stderr.log")).unwrap();
    assert!(stderr.contains("diagnóstico: ñandú — 漢字"), "{stderr}");
    assert_eq!(outcome.meta, read_meta(&case.meta()));

    let outcome = case.run("SALIDA=3");
    assert!(!outcome.completed());
    assert_eq!(
        (&outcome.meta["estado"], &outcome.meta["codigo_salida"]),
        (&json!("fallido"), &json!(3))
    );
    assert!(!outcome.meta.contains_key("causa_fallo"));
}

#[test]
fn only_a_terminado_state_counts_as_completed() {
    let outcome = |meta: Value| LaunchOutcome {
        meta: data(meta),
        history_warning: None,
    };
    assert!(outcome(json!({"estado": "terminado"})).completed());
    for meta in [
        json!({"estado": "fallido"}),
        json!({"estado": 0}),
        json!({}),
    ] {
        assert!(!outcome(meta).completed());
    }
}

#[test]
fn timeout_kills_own_tree_without_reclassifying() {
    let case = Case::new();
    let integration = integration("prueba-cli");
    let mut worker = case.worker(&integration, "HIJO\nERROR=cuota\nDORMIR=60");
    worker.timeout_s = 3;
    let started = Instant::now();
    let outcome = launch(worker).unwrap();
    assert!(started.elapsed() < Duration::from_secs(30));
    assert_eq!(outcome.meta["estado"], "timeout");
    assert_eq!(outcome.meta["codigo_salida"], 1);
    assert_eq!(outcome.meta["causa_fallo"], "infraestructura");
    assert_eq!(outcome.meta["metadatos"], json!({"error": "cuota"}));
    assert!(outcome.meta["duracion_s"].as_f64().unwrap() >= 3.0);
    assert_eq!(
        keys(&outcome.meta)[9..],
        [
            "fin",
            "duracion_s",
            "codigo_salida",
            "salida_existe",
            "metadatos",
            "causa_fallo",
            "detalle_error"
        ]
    );
    assert_eq!(outcome.meta["detalle_error"], "cuota");
    let grandchild: u32 = fs::read_to_string(format!("{}.hijo", case.report().display()))
        .unwrap()
        .parse()
        .unwrap();
    wait_for(|| !pid_is_alive(grandchild));
    assert!(!pid_is_alive(outcome.meta["pid"].as_u64().unwrap() as u32));
}

#[test]
fn file_cancellation_stops_worker_and_removes_marker() {
    let case = Case::new();
    let meta = case.meta();
    let requester = thread::spawn(move || {
        wait_for_pid(&meta);
        cancel(&meta).unwrap()
    });
    let outcome = case.run("DORMIR=60");
    assert_eq!(
        requester.join().unwrap(),
        json!({"solicitado": true, "meta": case.meta().display().to_string()})
    );
    assert_eq!(outcome.meta["estado"], "cancelado");
    assert_eq!(outcome.meta["codigo_salida"], 1);
    assert_eq!(outcome.meta["causa_fallo"], "infraestructura");
    assert!(!case.scratch.join("meta.cancelar").exists());
}

#[test]
fn a_marker_that_cannot_be_removed_still_closes_the_cancelled_worker() {
    let case = Case::new();
    let assignment = case.seed_assignment();
    let policy = policy();
    let causes = causes(&policy);
    let history = case.history();
    let integration = integration("prueba-cli");
    let mut worker = case.worker(&integration, "DORMIR=60");
    worker.assignment = Some(Assignment {
        id: assignment,
        history: &history,
        causes: &causes,
    });
    let marker = case.scratch.join("meta.cancelar");
    let (meta, locked) = (case.meta(), marker.clone());
    let holder = thread::spawn(move || {
        wait_for_pid(&meta);
        File::options()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .open(locked)
            .unwrap()
    });
    let error = launch(worker).unwrap_err();
    let held = holder.join().unwrap();
    assert!(
        matches!(&error, LaunchError::Io(ConfigStoreError::Io { path, .. }) if *path == marker),
        "{error:?}"
    );
    assert_eq!(closed_row(&history, assignment).0, "cancelado");
    let meta = read_meta(&case.meta());
    assert_eq!(
        (&meta["estado"], &meta["asignacion_id"]),
        (&json!("cancelado"), &json!(assignment))
    );
    drop(held);
}

#[test]
fn cancel_writes_the_marker_without_checking_meta() {
    let case = Case::new();
    let meta = case.scratch.join("ausente.meta.json");
    assert_eq!(
        cancel(&meta).unwrap(),
        json!({"solicitado": true, "meta": meta.display().to_string()})
    );
    assert_eq!(
        fs::read(case.scratch.join("ausente.meta.cancelar")).unwrap(),
        b"cancelar"
    );
    assert!(!meta.exists());
}

#[test]
fn report_does_not_imply_completed() {
    let case = Case::new();
    let outcome = case.run("SALIDA=1");
    assert_eq!(outcome.meta["salida_existe"], true);
    assert_eq!(outcome.meta["estado"], "fallido");
}

#[test]
fn meta_keeps_key_order_and_format() {
    let case = Case::new();
    let assignment = case.seed_assignment();
    let policy = policy();
    let causes = causes(&policy);
    let history = case.history();
    let integration = integration("prueba-cli");
    let slashed = |path: &Path| PathBuf::from(text(path).replace('\\', "//") + "/./");
    let mut worker = case.worker(
        &integration,
        "SESION=s-1\nSIN_INFORME\nINFORME=Hecho: ñandú",
    );
    worker.request.project = slashed(&case.project);
    worker.meta = PathBuf::from(text(&case.meta()).replace('\\', "/"));
    worker.assignment = Some(Assignment {
        id: assignment,
        history: &history,
        causes: &causes,
    });
    let outcome = launch(worker).unwrap();
    let bytes = fs::read(case.meta()).unwrap();
    let meta = read_meta(&case.meta());
    assert_eq!(meta, outcome.meta);
    let timestamp = Regex::new(r"^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\+00:00$").unwrap();
    assert!(timestamp.is_match(meta["inicio"].as_str().unwrap()));
    assert!(timestamp.is_match(meta["fin"].as_str().unwrap()));
    let duration = &meta["duracion_s"];
    assert!(duration.is_f64(), "{duration}");
    let quoted = |value: &str| serde_json::to_string(value).unwrap();
    let expected = [
        "{".to_owned(),
        r#"  "argv": ["#.into(),
        format!("    {},", quoted(&text(&env::current_exe().unwrap()))),
        r#"    "--exact","#.into(),
        r#"    "--ignored","#.into(),
        r#"    "--nocapture","#.into(),
        r#"    "fixture::fake_worker""#.into(),
        "  ],".into(),
        format!(r#"  "cwd": {},"#, quoted(&text(&case.project))),
        format!(r#"  "inicio": "{}","#, meta["inicio"].as_str().unwrap()),
        r#"  "estado": "terminado","#.into(),
        r#"  "timeout_s": 30,"#.into(),
        format!(
            r#"  "stdout": {},"#,
            quoted(&text(&case.scratch.join("meta.stdout.log")))
        ),
        format!(
            r#"  "stderr": {},"#,
            quoted(&text(&case.scratch.join("meta.stderr.log")))
        ),
        format!(r#"  "pid": {},"#, meta["pid"]),
        r#"  "entorno": {"#.into(),
        r#"    "ORQ_A7_FIXTURE": "trabajador","#.into(),
        r#"    "ORQ_A7_MODEL": "modelo-1","#.into(),
        format!(r#"    "ORQ_A7_REPORT": {}"#, quoted(&text(&case.report()))),
        "  },".into(),
        format!(r#"  "fin": "{}","#, meta["fin"].as_str().unwrap()),
        format!(r#"  "duracion_s": {duration},"#),
        r#"  "codigo_salida": 0,"#.into(),
        r#"  "salida_existe": true,"#.into(),
        r#"  "metadatos": {"#.into(),
        r#"    "sesion": "s-1""#.into(),
        "  },".into(),
        r#"  "salida_origen": "último mensaje del trabajador","#.into(),
        format!(r#"  "asignacion_id": {assignment}"#),
        "}".into(),
    ]
    .join("\n");
    assert_eq!(String::from_utf8(bytes).unwrap(), expected);
    assert_eq!(
        fs::read(case.report()).unwrap(),
        "Hecho: ñandú\n".as_bytes()
    );
    assert!(!case.scratch.join("meta.tmp").exists());
}

#[test]
fn assignment_records_pid_and_closes_with_outcome() {
    let case = Case::new();
    let assignment = case.seed_assignment();
    let policy = policy();
    let causes = causes(&policy);
    let history = case.history();
    let integration = integration("prueba-cli");
    let mut worker = case.worker(&integration, "SESION=s-1\nSIN_INFORME\nERROR=cuota");
    worker.assignment = Some(Assignment {
        id: assignment,
        history: &history,
        causes: &causes,
    });
    let outcome = launch(worker).unwrap();
    assert_eq!(outcome.meta["estado"], "fallido");
    assert_eq!(outcome.meta["causa_fallo"], "cuota");
    assert_eq!(outcome.meta["asignacion_id"], assignment);
    let row: Vec<Value> = rusqlite::Connection::open(&history)
        .unwrap()
        .query_row(
            "SELECT estado, causa_fallo, codigo_salida, duracion_s, fin, pid FROM asignaciones WHERE id=?",
            [assignment],
            |row| {
                Ok(vec![
                    json!(row.get::<_, String>(0)?),
                    json!(row.get::<_, Option<String>>(1)?),
                    json!(row.get::<_, Option<i64>>(2)?),
                    json!(row.get::<_, Option<f64>>(3)?),
                    json!(row.get::<_, Option<String>>(4)?),
                    json!(row.get::<_, Option<i64>>(5)?),
                ])
            },
        )
        .unwrap();
    assert_eq!(
        row,
        [
            "estado",
            "causa_fallo",
            "codigo_salida",
            "duracion_s",
            "fin",
            "pid"
        ]
        .map(|key| outcome.meta[key].clone())
    );
}

#[test]
fn missing_assignment_is_rejected_before_any_write() {
    let case = Case::new();
    case.seed_assignment();
    let policy = policy();
    let causes = causes(&policy);
    let history = case.history();
    let integration = integration("prueba-cli");
    let mut worker = case.worker(&integration, "SALIDA=0");
    worker.assignment = Some(Assignment {
        id: 999,
        history: &history,
        causes: &causes,
    });
    let error = launch(worker).unwrap_err();
    assert!(matches!(error, LaunchError::Rejected(_)), "{error:?}");
    assert_eq!(error.to_string(), "asignación 999 inexistente");
    assert!(!case.meta().exists());
    assert!(!case.scratch.join("meta.stdout.log").exists());
}

#[test]
fn a_root_history_named_with_another_case_waits_for_the_data_lock() {
    let case = Case::new();
    fs::create_dir_all(case.root.path()).unwrap();
    drop(History::open(&case.root.history()).unwrap());
    let policy = policy();
    let causes = causes(&policy);
    let history = case.root.path().join("HISTORICO.SQLITE3");
    let assignment = Assignment {
        id: 1,
        history: &history,
        causes: &causes,
    };
    let exclusive = case.root.lock_exclusive().unwrap();
    thread::scope(|scope| {
        let closing = scope.spawn(|| close_unstarted(&assignment, &case.root));
        thread::sleep(Duration::from_millis(500));
        assert!(!closing.is_finished());
        drop(exclusive);
        closing.join().unwrap().unwrap();
    });
}

#[test]
fn a_history_replaced_during_the_run_is_left_untouched() {
    let case = Case::new();
    let assignment = case.seed_assignment();
    fs::copy(case.history(), case.root.history()).unwrap();
    fs::write(case.root.providers(), DEFAULT_PROVIDERS).unwrap();
    fs::write(case.root.policy(), DEFAULT_POLICY).unwrap();
    let fresh = case.dir.path().join("importado");
    fs::create_dir(&fresh).unwrap();
    let sources = DataFiles {
        providers: fresh.join("proveedores.json"),
        policy: fresh.join("politica.json"),
        history: fresh.join("historico.sqlite3"),
    };
    fs::write(&sources.providers, DEFAULT_PROVIDERS).unwrap();
    fs::write(&sources.policy, DEFAULT_POLICY).unwrap();
    drop(History::open(&sources.history).unwrap());
    let policy = policy();
    let causes = causes(&policy);
    let history = case.root.history();
    let integration = integration("prueba-cli");
    let mut worker = case.worker(&integration, "DORMIR=3");
    worker.assignment = Some(Assignment {
        id: assignment,
        history: &history,
        causes: &causes,
    });
    let root = case.root.clone();
    let stdout = case.scratch.join("meta.stdout.log");
    let importer = thread::spawn(move || {
        wait_for(|| fs::read_to_string(&stdout).is_ok_and(|text| text.contains("cwd:")));
        replace(&root.lock_exclusive().unwrap(), &root, &sources).unwrap()
    });

    let outcome = launch(worker).unwrap();

    let backup = importer.join().unwrap();
    assert!(outcome.completed());
    assert!(!outcome.meta.contains_key("asignacion_id"));
    assert_eq!(
        outcome.history_warning.unwrap(),
        format!(
            "aviso: el histórico {} cambió durante el trabajo; no se registra la asignación {assignment}",
            history.display()
        )
    );
    let imported: i64 = rusqlite::Connection::open(&history)
        .unwrap()
        .query_row("SELECT count(*) FROM asignaciones", [], |row| row.get(0))
        .unwrap();
    assert_eq!(imported, 0);
    let previous: String = rusqlite::Connection::open(backup.join("historico.sqlite3"))
        .unwrap()
        .query_row(
            "SELECT estado FROM asignaciones WHERE id=?",
            [assignment],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(previous, "lanzado");
}

#[test]
fn brief_by_file_writes_combined_brief_and_empty_stdin() {
    let case = Case::new();
    let integration = integration("prueba-archivo");
    let mut worker = case.worker(&integration, "uno\r\nlínea");
    worker
        .request
        .briefs
        .push(Brief::File(case.brief("pista.md", "dos\rtres\n")));
    worker.request.brief_ref = Some(PathBuf::from("ignorado.md"));
    let outcome = launch(worker).unwrap();
    let combined = case.scratch.join("meta.brief.md");
    assert_eq!(
        fs::read(&combined).unwrap(),
        "uno\nlínea\n\ndos\ntres\n".as_bytes()
    );
    assert_eq!(
        outcome.meta["entorno"]["ORQ_A7_BRIEF_REF"],
        text(&combined).as_str()
    );
    assert_eq!(outcome.meta["estado"], "terminado");
    assert!(
        fs::read_to_string(case.report())
            .unwrap()
            .contains("uno\nlínea")
    );
}

#[test]
fn native_and_unresolvable_launches_are_rejected() {
    let case = Case::new();
    let native = integration("prueba-nativa");
    let error = launch(case.worker(&native, "SALIDA=0")).unwrap_err();
    assert!(matches!(error, LaunchError::Native));
    assert_eq!(
        error.to_string(),
        "integración nativa: lánzala con la herramienta del orquestador usando 'comando'"
    );
    let cli = integration("prueba-cli");
    let mut worker = case.worker(&cli, "SALIDA=0");
    worker.request.model = "ausente".into();
    let error = launch(worker).unwrap_err();
    assert!(matches!(error, LaunchError::Rejected(_)), "{error:?}");
    assert_eq!(
        error.to_string(),
        "no se encuentra 'orq-a7-ausente' en PATH"
    );
    assert!(!case.scratch.join("meta.stdout.log").exists());
}

#[test]
fn adapter_metadata_classifies_failures_and_keeps_the_report_origin() {
    let case = Case::new();
    let outcome = case.run("SESION=s-2\nSIN_INFORME\nERROR=cuota");
    assert_eq!(
        (&outcome.meta["estado"], &outcome.meta["causa_fallo"]),
        (&json!("fallido"), &json!("cuota"))
    );
    assert_eq!(
        outcome.meta["metadatos"],
        json!({"sesion": "s-2", "error": "cuota"})
    );
    assert_eq!(
        keys(&outcome.meta)[12..],
        ["salida_existe", "metadatos", "causa_fallo", "detalle_error"]
    );

    let outcome = case.run("ERROR=permisos");
    assert_eq!(outcome.meta["causa_fallo"], "permisos");
    let outcome = case.run("ERROR=permisos\nINFORME=hecho");
    assert_eq!(outcome.meta["estado"], "terminado");
    assert!(!outcome.meta.contains_key("salida_origen"));

    let outcome = case.run("FALLA_METADATOS");
    assert_eq!(outcome.meta["estado"], "terminado");
    assert_eq!(
        outcome.meta["metadatos"],
        json!({"error": "metadatos ilegibles"})
    );
    assert_eq!(outcome.meta["detalle_error"], "metadatos ilegibles");
}

#[test]
fn launch_writes_only_the_expected_files() {
    let case = Case::new();
    case.run("SALIDA=0");
    assert_eq!(files(case.root.path()), Vec::<PathBuf>::new());
    let names: Vec<String> = files(&case.scratch)
        .iter()
        .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        names,
        [
            "brief.md",
            "informe.md",
            "meta.json",
            "meta.stderr.log",
            "meta.stdout.log"
        ]
    );
}

#[test]
fn provider_resources_are_materialized_byte_identical() {
    let case = Case::new();
    let relative = Path::new(env!("CARGO_PKG_VERSION"))
        .join("kimi")
        .join("kimi-revisor.md");
    let path = case.root.resources().join(&relative);
    let adapter = TestAdapter {
        resource: Some(relative),
    };
    let integration = integration("prueba-cli");
    for previous in [None, Some("antiguo".as_bytes()), Some(RESOURCE)] {
        if let Some(previous) = previous {
            fs::write(&path, previous).unwrap();
        }
        let mut worker = case.worker(&integration, "SALIDA=0");
        worker.adapter = &adapter;
        assert!(launch(worker).unwrap().completed());
        assert_eq!(fs::read(&path).unwrap(), RESOURCE);
        assert_eq!(files(path.parent().unwrap()), std::slice::from_ref(&path));
    }
    fs::remove_file(case.meta()).unwrap();
    fs::remove_file(case.scratch.join("meta.stdout.log")).unwrap();
    for (resources_dir, relative) in [
        (case.root.path().to_path_buf(), PathBuf::from("fuera.md")),
        (case.root.resources(), Path::new("..").join("fuera.md")),
        (case.root.resources(), PathBuf::new()),
    ] {
        let adapter = TestAdapter {
            resource: Some(relative),
        };
        let mut worker = case.worker(&integration, "SALIDA=0");
        worker.adapter = &adapter;
        worker.request.resources_dir = resources_dir;
        let error = launch(worker).unwrap_err();
        assert!(
            matches!(&error, LaunchError::Io(ConfigStoreError::Io { source, .. }) if source.kind() == std::io::ErrorKind::InvalidInput),
            "{error:?}"
        );
        assert!(!case.root.path().join("fuera.md").exists());
        assert!(!case.meta().exists());
        assert!(!case.scratch.join("meta.stdout.log").exists());
    }
}

#[test]
fn text_briefs_keep_their_position_between_files() {
    let case = Case::new();
    let integration = integration("prueba-archivo");
    let mut worker = case.worker(&integration, "común");
    worker.request.briefs.extend([
        Brief::Text("pista ñandú — 漢字\r\n".into()),
        Brief::File(case.brief("final.md", "SALIDA=0")),
    ]);
    assert!(launch(worker).unwrap().completed());
    assert_eq!(
        fs::read_to_string(case.scratch.join("meta.brief.md")).unwrap(),
        "común\n\npista ñandú — 漢字\n\n\nSALIDA=0"
    );
}

#[test]
fn progress_streams_each_transcript_event_once_while_the_worker_runs() {
    let case = Case::new();
    let integration = integration("prueba-cli");
    let brief = "TEXTO=uno\nTEXTO=dos ñ\nTEXTO=uno\nDORMIR=2";
    let received = Mutex::new(Vec::new());
    let sink = |line: &str| {
        received
            .lock()
            .unwrap()
            .push((line.to_owned(), Instant::now()));
    };
    let mut worker = case.worker(&integration, brief);
    worker.progress = Some(&sink);
    let outcome = launch(worker).unwrap();
    let finished = Instant::now();
    let received = received.into_inner().unwrap();
    let texts: Vec<&str> = received.iter().map(|(text, _)| text.as_str()).collect();
    assert_eq!(texts, ["asistente: uno", "asistente: dos ñ"]);
    assert!(finished.duration_since(received[0].1) >= Duration::from_secs(1));
    assert_eq!(stable(&outcome.meta), stable(&case.run(brief).meta));

    let received = Mutex::new(Vec::new());
    let sink = |line: &str| received.lock().unwrap().push(line.to_owned());
    let mut worker = case.worker(&integration, "TEXTO=al salir");
    worker.progress = Some(&sink);
    assert!(launch(worker).unwrap().completed());
    assert_eq!(received.into_inner().unwrap(), ["asistente: al salir"]);
}

fn failing_sink(line: &str) {
    panic!("sink: {line}");
}

#[test]
fn a_panicking_progress_sink_does_not_lose_the_outcome() {
    let case = Case::new();
    let integration = integration("prueba-cli");
    let mut worker = case.worker(&integration, "TEXTO=uno\nSALIDA=0");
    worker.progress = Some(&failing_sink);
    let outcome = launch(worker).unwrap();
    assert!(outcome.completed());
    assert_eq!(outcome.meta, read_meta(&case.meta()));
}

fn closed_row(history: &Path, assignment: i64) -> (String, Option<String>, Option<String>) {
    rusqlite::Connection::open(history)
        .unwrap()
        .query_row(
            "SELECT estado, causa_fallo, metricas FROM asignaciones WHERE id=?",
            [assignment],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap()
}

#[test]
fn missing_folders_are_created_before_the_first_write() {
    let case = Case::new();
    let integration = integration("prueba-cli");
    let meta = case.dir.path().join("no existe").join("meta.json");
    let scratch = case.dir.path().join("scratch nuevo");
    let report = case.dir.path().join("informes ñ").join("informe.md");
    let mut worker = case.worker(&integration, "SALIDA=0");
    worker.meta = meta.clone();
    worker.request.scratch = Some(scratch.clone());
    worker.request.report = Some(report.clone());
    assert!(launch(worker).unwrap().completed());
    assert!(meta.is_file());
    assert!(scratch.is_dir());
    assert!(report.is_file());
}

#[test]
fn a_folder_that_cannot_be_created_names_its_path() {
    let case = Case::new();
    let blocker = case.scratch.join("archivo");
    fs::write(&blocker, "").unwrap();
    let integration = integration("prueba-cli");
    let mut worker = case.worker(&integration, "SALIDA=0");
    worker.meta = blocker.join("meta.json");
    let error = launch(worker).unwrap_err();
    assert!(
        matches!(&error, LaunchError::Io(ConfigStoreError::Io { path, .. }) if *path == blocker),
        "{error:?}"
    );
    assert!(
        error
            .to_string()
            .starts_with(&format!("no se pudo acceder a {}: ", blocker.display())),
        "{error}"
    );
    assert!(!case.scratch.join("meta.stdout.log").exists());
}

#[test]
fn quota_after_delivery_completes_with_a_warning_and_merges_metrics() {
    let case = Case::new();
    let assignment = case.seed_assignment();
    let previous = json!({"cuota": [{"presupuesto": "p", "delta_pct": 2, "observado": true}]});
    rusqlite::Connection::open(case.history())
        .unwrap()
        .execute(
            "UPDATE asignaciones SET metricas=? WHERE id=?",
            (previous.to_string(), assignment),
        )
        .unwrap();
    let policy = policy();
    let causes = causes(&policy);
    let history = case.history();
    let integration = integration("prueba-cli");
    let error = "cuota: Individual quota reached.\tResets in 1h1m3s.";
    let mut worker = case.worker(&integration, &format!("ERROR={error}"));
    worker.assignment = Some(Assignment {
        id: assignment,
        history: &history,
        causes: &causes,
    });
    let outcome = launch(worker).unwrap();
    assert!(outcome.completed());
    assert_eq!(outcome.meta["aviso"], "cuota");
    assert!(!outcome.meta.contains_key("causa_fallo"));
    assert!(!outcome.meta.contains_key("salida_origen"));
    assert_eq!(
        outcome.meta["detalle_error"],
        "cuota: Individual quota reached. Resets in 1h1m3s."
    );
    let finished = DateTime::parse_from_rfc3339(outcome.meta["fin"].as_str().unwrap()).unwrap();
    let reset = (finished + TimeDelta::seconds(3663)).to_rfc3339();
    assert!(reset.ends_with("+00:00"), "{reset}");
    assert_eq!(outcome.meta["reset_cuota"], reset.as_str());
    assert_eq!(
        keys(&outcome.meta)[13..],
        [
            "metadatos",
            "aviso",
            "detalle_error",
            "reset_cuota",
            "asignacion_id"
        ]
    );
    let (state, cause, metrics) = closed_row(&history, assignment);
    assert_eq!((state.as_str(), cause), ("terminado", None));
    let mut expected = previous;
    expected["aviso"] = "cuota".into();
    expected["reset_cuota"] = reset.into();
    assert_eq!(
        serde_json::from_str::<Value>(&metrics.unwrap()).unwrap(),
        expected
    );
}

#[test]
fn a_report_older_than_the_launch_is_not_a_delivery() {
    let case = Case::new();
    fs::write(case.report(), "anterior").unwrap();
    File::options()
        .write(true)
        .open(case.report())
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(3600))
        .unwrap();
    let outcome = case.run("SIN_INFORME\nINFORME=nuevo\nERROR=cuota sin reset");
    assert_eq!(
        (&outcome.meta["estado"], &outcome.meta["causa_fallo"]),
        (&json!("fallido"), &json!("cuota"))
    );
    for key in ["aviso", "reset_cuota", "salida_origen"] {
        assert!(!outcome.meta.contains_key(key), "{key}");
    }
    assert_eq!(fs::read_to_string(case.report()).unwrap(), "anterior");
}

#[test]
fn a_failed_report_write_still_closes_the_assignment() {
    let case = Case::new();
    let assignment = case.seed_assignment();
    let policy = policy();
    let causes = causes(&policy);
    let history = case.history();
    let integration = integration("prueba-cli");
    let report = case.scratch.join("informe?.md");
    let mut worker = case.worker(&integration, "SIN_INFORME\nINFORME=hecho");
    worker.request.report = Some(report.clone());
    worker.assignment = Some(Assignment {
        id: assignment,
        history: &history,
        causes: &causes,
    });
    let error = launch(worker).unwrap_err();
    assert!(
        matches!(&error, LaunchError::Io(ConfigStoreError::Io { path, .. }) if *path == report),
        "{error:?}"
    );
    assert_eq!(closed_row(&history, assignment).0, "terminado");
    assert_eq!(read_meta(&case.meta())["asignacion_id"], assignment);
}

#[test]
fn relative_resets_accept_spaces_between_units() {
    let finished = DateTime::parse_from_rfc3339("2026-12-13T18:00:00+00:00")
        .unwrap()
        .to_utc();
    for (text, seconds) in [
        ("Resets in 1h1m3s.", 3663),
        ("Resets in 1h 30m", 5400),
        ("resets in 2m 5s", 125),
        ("Resets in 45s", 45),
    ] {
        assert_eq!(
            quota_reset(text, finished),
            Some(finished + TimeDelta::seconds(seconds)),
            "{text}"
        );
    }
    assert_eq!(quota_reset("Resets in a while", finished), None);
}

#[test]
fn closing_a_launch_keeps_existing_metrics_and_evidences() {
    let case = Case::new();
    let assignment = case.seed_assignment();
    let history = case.history();
    rusqlite::Connection::open(&history)
        .unwrap()
        .execute(
            "UPDATE asignaciones SET metricas=?, evidencias=? WHERE id=?",
            (r#"{"turnos":1}"#, r#"["x"]"#, assignment),
        )
        .unwrap();
    let policy = policy();
    let causes = causes(&policy);
    let integration = integration("prueba-cli");
    let mut worker = case.worker(&integration, "SALIDA=0");
    worker.assignment = Some(Assignment {
        id: assignment,
        history: &history,
        causes: &causes,
    });
    assert!(launch(worker).unwrap().completed());
    let (state, cause, metrics) = closed_row(&history, assignment);
    assert_eq!((state.as_str(), cause), ("terminado", None));
    assert_eq!(metrics.as_deref(), Some(r#"{"turnos":1}"#));
    let evidences: Option<String> = rusqlite::Connection::open(&history)
        .unwrap()
        .query_row(
            "SELECT evidencias FROM asignaciones WHERE id=?",
            [assignment],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(evidences.as_deref(), Some(r#"["x"]"#));
}
