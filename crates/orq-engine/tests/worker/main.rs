#![cfg(windows)]

mod fixture;

use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use orq_core::config::{CRITICALITIES, Integration, Policy};
use orq_core::projection::WorkerRole;
use orq_core::provider::{
    IntegrationDescriptor, IntegrationKind, ProviderDescriptor, ProviderFeature,
};
use orq_engine::providers::{
    AdapterError, Availability, CommandOutput, CommandRequest, CommandRunner, LaunchRequest,
    LaunchSpec, NativeSpec, ObservedEvent, ObservedRun, ProbeRequest, ProcessSession, ProcessSpec,
    ProviderAdapter, ProviderIo, ProviderResource, Registry, SessionMetadata, SessionRequest,
    StdinKind, TranscriptContext, TranscriptRecord, WorkerExit, WorkerOutcome,
};
use orq_engine::store::config::{DEFAULT_POLICY, DEFAULT_PROVIDERS};
use orq_engine::store::legacy::History;
use orq_engine::store::paths::{DataFiles, DataRoot, PathEnv};
use orq_engine::store::portable::replace;
use orq_engine::supervisor::process::pid_is_alive;
use orq_engine::supervisor::worker::{
    Assignment, HostedRun, LaunchError, LaunchOutcome, WorkerLaunch, cancel, launch,
};
use regex::Regex;
use serde_json::{Map, Value, json};
use tempfile::TempDir;
use uuid::Uuid;

const WAIT: Duration = Duration::from_secs(15);
const VOLATILE: [&str; 4] = ["inicio", "fin", "pid", "duracion_s"];
const RESOURCE: &[u8] = "---\r\ntools: [Read, Glob]\r\n---\r\nñ\n".as_bytes();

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
            "cuota" => failed("cuota"),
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

    fn normalize(
        &self,
        _record: &TranscriptRecord,
        _context: &mut TranscriptContext,
    ) -> Result<Vec<ObservedEvent>, AdapterError> {
        Ok(Vec::new())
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
                briefs: vec![self.brief("brief.md", brief)],
                resources_dir: self.root.resources(),
            },
            meta: self.meta(),
            timeout_s: 30,
            assignment: None,
            data_root: &self.root,
            hosted: None,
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

    fn hosted(&self) -> (HostedRun, PathBuf) {
        let run_id = Uuid::new_v4();
        let run_dir = self.root.run_dir(run_id);
        fs::create_dir_all(&run_dir).unwrap();
        let hosted = HostedRun::resolve(
            &self.root,
            run_id.to_string().into(),
            run_dir.clone().into(),
        )
        .unwrap();
        (hosted, run_dir)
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

fn junction(link: &Path, target: &Path) {
    let status = Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()
        .unwrap()
        .status;
    assert!(status.success());
}

fn wait_for(mut ready: impl FnMut() -> bool) {
    let until = Instant::now() + WAIT;
    while !ready() {
        assert!(Instant::now() < until, "timed out");
        thread::sleep(Duration::from_millis(25));
    }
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
            "causa_fallo"
        ]
    );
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
        thread::sleep(Duration::from_millis(1500));
        cancel(&meta).unwrap()
    });
    let outcome = case.run("DORMIR=60");
    assert_eq!(
        requester.join().unwrap(),
        json!({"solicitado": true, "meta": case.meta().display().to_string()})
    );
    assert_eq!(outcome.meta["estado"], "cancelado");
    assert_eq!(outcome.meta["codigo_salida"], 1);
    assert!(!outcome.meta.contains_key("causa_fallo"));
    assert!(!case.scratch.join("meta.cancelar").exists());
}

#[test]
fn cancel_writes_python_marker_without_checking_meta() {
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
fn meta_matches_python_bytes() {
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
    .join("\r\n");
    assert_eq!(String::from_utf8(bytes).unwrap(), expected);
    assert_eq!(
        fs::read(case.report()).unwrap(),
        "Hecho: ñandú\r\n".as_bytes()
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
    let mut worker = case.worker(&integration, "SESION=s-1\nERROR=cuota");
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
        .push(case.brief("pista.md", "dos\rtres\n"));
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
fn adapter_metadata_classification_and_report_follow_python() {
    let case = Case::new();
    let outcome = case.run("SESION=s-2\nERROR=cuota");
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
        ["salida_existe", "metadatos", "causa_fallo"]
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
}

#[test]
fn hosted_launch_writes_record_lifecycle_and_keeps_meta() {
    let case = Case::new();
    let assignment = case.seed_assignment();
    let policy = policy();
    let causes = causes(&policy);
    let history = case.history();
    let (hosted, run_dir) = case.hosted();
    let workers = run_dir.join("workers");
    let integration = integration("prueba-cli");
    let brief = "DORMIR=2\nSESION=s-9\nclave sk-abcdefghijklmnopqrstuvwxyz";
    let mut worker = case.worker(&integration, brief);
    worker.hosted = Some(hosted);
    worker.assignment = Some(Assignment {
        id: assignment,
        history: &history,
        causes: &causes,
    });
    let outcome = thread::scope(|scope| {
        let running = scope.spawn(|| launch(worker).unwrap());
        wait_for(|| {
            records(&workers)
                .first()
                .and_then(|path| record(path))
                .is_some_and(|record| record["state"] == "running" && record["pid"].is_u64())
        });
        running.join().unwrap()
    });
    assert_eq!(outcome.handoff_warning, None);
    let paths = records(&workers);
    assert_eq!(paths.len(), 1);
    let record = record(&paths[0]).unwrap();
    assert_eq!(keys(&record), RECORD_KEYS);
    let launch_id: Uuid = record["launchId"].as_str().unwrap().parse().unwrap();
    assert_eq!(paths[0], workers.join(format!("{launch_id}.json")));
    let report = record["report"].as_str().unwrap().to_owned();
    assert!(
        report.contains("clave [redactado]") && !report.contains("sk-"),
        "{report}"
    );
    let started = outcome.meta["inicio"]
        .as_str()
        .unwrap()
        .replace("+00:00", "Z");
    let ended = outcome.meta["fin"].as_str().unwrap().replace("+00:00", "Z");
    assert_eq!(
        Value::Object(record),
        json!({
            "launchId": launch_id,
            "assignmentId": assignment,
            "taskId": "T1",
            "provider": "prueba",
            "integration": "prueba-cli",
            "model": "modelo-1",
            "effort": "high",
            "role": "implementation",
            "selectionReason": "Calidad demostrada",
            "cwd": text(&case.project),
            "pid": outcome.meta["pid"],
            "metaPath": text(&case.meta()),
            "stdoutPath": outcome.meta["stdout"],
            "stderrPath": outcome.meta["stderr"],
            "reportPath": text(&case.report()),
            "sessionId": "s-9",
            "state": "completed",
            "startedAt": started,
            "endedAt": ended,
            "exitCode": 0,
            "report": report,
        })
    );

    let mut plain = case.worker(&integration, brief);
    plain.assignment = Some(Assignment {
        id: assignment,
        history: &history,
        causes: &causes,
    });
    let unhosted = launch(plain).unwrap();
    assert_eq!(stable(&unhosted.meta), stable(&outcome.meta));
    assert_eq!(records(&workers), paths);
}

const RECORD_KEYS: [&str; 21] = [
    "launchId",
    "assignmentId",
    "taskId",
    "provider",
    "integration",
    "model",
    "effort",
    "role",
    "selectionReason",
    "cwd",
    "pid",
    "metaPath",
    "stdoutPath",
    "stderrPath",
    "reportPath",
    "sessionId",
    "state",
    "startedAt",
    "endedAt",
    "exitCode",
    "report",
];

fn records(workers: &Path) -> Vec<PathBuf> {
    files(workers)
        .into_iter()
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "json")
        })
        .collect()
}

fn record(path: &Path) -> Option<Map<String, Value>> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

#[test]
fn hosted_context_requires_valid_owned_run_directory() {
    let case = Case::new();
    let run_id = Uuid::new_v4();
    let run_dir = case.root.run_dir(run_id);
    let resolve = |id: &str, dir: &Path| {
        HostedRun::resolve(&case.root, OsString::from(id), dir.as_os_str().to_owned())
    };
    assert_eq!(resolve(&run_id.to_string(), &run_dir), None);
    fs::create_dir_all(&run_dir).unwrap();
    assert!(resolve(&run_id.to_string(), &run_dir).is_some());
    assert!(resolve(&run_id.to_string().to_uppercase(), &run_dir).is_some());
    assert_eq!(resolve("no-es-uuid", &run_dir), None);
    let other = case.root.run_dir(Uuid::new_v4());
    fs::create_dir_all(&other).unwrap();
    assert_eq!(resolve(&run_id.to_string(), &other), None);
    let outside = case.dir.path().join("fuera").join(run_id.to_string());
    fs::create_dir_all(&outside).unwrap();
    assert_eq!(resolve(&run_id.to_string(), &outside), None);
    let link = case.dir.path().join("enlace");
    junction(&link, &run_dir);
    assert_eq!(resolve(&run_id.to_string(), &link), None);
    let linked_id = Uuid::new_v4();
    junction(&case.root.run_dir(linked_id), &outside);
    assert_eq!(
        resolve(&linked_id.to_string(), &case.root.run_dir(linked_id)),
        None
    );
}

#[test]
fn unhosted_launch_writes_only_python_files() {
    let case = Case::new();
    let outcome = case.run("SALIDA=0");
    assert!(outcome.handoff_warning.is_none());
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
fn handoff_write_failure_warns_once_without_changing_meta() {
    let case = Case::new();
    let (hosted, run_dir) = case.hosted();
    fs::write(run_dir.join("workers"), "no es un directorio").unwrap();
    let integration = integration("prueba-cli");
    let mut worker = case.worker(&integration, "SALIDA=0");
    worker.hosted = Some(hosted);
    let outcome = launch(worker).unwrap();
    let warning = outcome.handoff_warning.clone().unwrap();
    assert!(
        warning.starts_with("aviso: no se pudo escribir el registro de lanzamiento "),
        "{warning}"
    );
    assert!(!warning.contains('\n') && warning.chars().count() <= 300);
    assert!(outcome.completed());
    assert_eq!(stable(&outcome.meta), stable(&case.run("SALIDA=0").meta));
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
            matches!(&error, LaunchError::Io(error) if error.kind() == std::io::ErrorKind::InvalidInput),
            "{error:?}"
        );
        assert!(!case.root.path().join("fuera.md").exists());
        assert!(!case.meta().exists());
        assert!(!case.scratch.join("meta.stdout.log").exists());
    }
}
