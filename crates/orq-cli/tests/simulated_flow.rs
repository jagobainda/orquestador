mod support;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};

use orq_engine::supervisor::process::pid_is_alive;
use serde_json::{Value, json};
use support::{ChildGuard, text};
use tempfile::TempDir;

const WAIT: Duration = Duration::from_secs(30);

struct Flow {
    dir: TempDir,
}

impl Flow {
    fn new() -> Self {
        let flow = Self {
            dir: tempfile::tempdir().unwrap(),
        };
        fs::create_dir_all(flow.path("bin")).unwrap();
        flow
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn text_path(&self, name: &str) -> String {
        self.path(name).display().to_string()
    }

    fn repo(&self) -> String {
        self.dir.path().display().to_string()
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = support::clean_orq_command();
        command
            .env("PATH", self.path("bin"))
            .env("ORQ_DATA_DIR", self.path("datos"))
            .env("ORQUESTADOR_SIMULADO", "1")
            .env("ORQ_SIMULATED_BIN", fake_worker())
            .arg("--config")
            .arg(fixture("proveedores.json"))
            .arg("--politica")
            .arg(policy())
            .arg("--db")
            .arg(self.path("h.sqlite3"))
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    fn json(&self, args: &[&str]) -> Value {
        let output = self.run(args);
        assert!(
            output.status.success(),
            "{args:?}: {}",
            text(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).unwrap()
    }

    fn write(&self, name: &str, body: &str) -> String {
        fs::write(self.path(name), body).unwrap();
        self.text_path(name)
    }

    fn record(&self, kind: &str, data: Value) -> Value {
        self.json(&["registrar", kind, "--datos", &data.to_string()])
    }

    fn prepare_capacity(&self) -> String {
        let capacity = self.text_path("capacidad.json");
        self.json(&[
            "capacidad",
            "--orquestador",
            "sim/a",
            "--capacidad",
            &capacity,
        ]);
        self.json(&[
            "cuota",
            "--presupuesto",
            "sim-plan",
            "--restante",
            "80",
            "--fuente",
            "panel",
            "--capacidad",
            &capacity,
        ]);
        capacity
    }

    fn assignment(&self) -> String {
        self.record(
            "ejecucion",
            json!({"id": "E1", "orquestador_proveedor": "sim", "orquestador_modelo": "a"}),
        );
        self.record("tarea", json!({"ejecucion_id": "E1", "id": "T1", "rol": "implementacion",
                                    "categorias": ["implementacion"], "complejidad": 2, "criticidad": "media"}));
        self.record(
            "asignacion",
            json!({"ejecucion_id": "E1", "tarea_id": "T1", "proveedor": "sim",
                                         "modelo": "a", "adaptador": "simulado"}),
        )["asignacion_id"]
            .to_string()
    }

    fn launch_command(&self, brief: &str, extra: &[&str]) -> Command {
        let brief = self.write("brief.md", brief);
        let report = self.text_path("informe.md");
        let meta = self.text_path("meta.json");
        self.launch_to(&brief, &meta, &report, extra)
    }

    fn launch_to(&self, brief: &str, meta: &str, report: &str, extra: &[&str]) -> Command {
        let repo = self.repo();
        let mut args = vec![
            "lanzar",
            "--proveedor",
            "sim",
            "--modelo",
            "a",
            "--rol",
            "implementacion",
            "--repo",
            &repo,
            "--salida",
            report,
            "--brief",
            brief,
            "--meta",
            meta,
        ];
        args.extend(extra);
        self.command(&args)
    }

    fn assignment_row(&self, assignment: &str) -> Value {
        rusqlite::Connection::open(self.path("h.sqlite3"))
            .unwrap()
            .query_row(
                "SELECT estado, causa_fallo, duracion_s, codigo_salida FROM asignaciones WHERE id=?",
                [assignment.parse::<i64>().unwrap()],
                |row| {
                    Ok(json!([
                        row.get::<_, String>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, Option<f64>>(2)?,
                        row.get::<_, Option<i64>>(3)?
                    ]))
                },
            )
            .unwrap()
    }

    fn launch(&self, brief: &str, extra: &[&str]) -> (Output, Value) {
        let output = self.launch_command(brief, extra).output().unwrap();
        let meta = serde_json::from_slice(&output.stdout).unwrap();
        (output, meta)
    }

    fn report(&self) -> String {
        fs::read_to_string(self.path("informe.md")).unwrap()
    }

    fn grandchild(&self) -> Option<u32> {
        fs::read_to_string(self.path("informe.md.hijo"))
            .ok()?
            .parse()
            .ok()
    }

    fn last_assignment_state(&self) -> Value {
        self.json(&["historial", "--json"])[0]["estado"].clone()
    }
}

fn fixture(name: &str) -> PathBuf {
    support::fixture("fixtures", name)
}

fn policy() -> PathBuf {
    support::fixture("selection", "politica.json")
}

fn fake_worker() -> &'static Path {
    static FAKE: OnceLock<PathBuf> = OnceLock::new();
    FAKE.get_or_init(|| {
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../e2e/fake-cli/src/main.rs")
            .canonicalize()
            .unwrap();
        support::compile_fake("orq-simulated-flow", "fake-worker", &source)
    })
}

fn wait_for(mut ready: impl FnMut() -> bool) {
    let until = Instant::now() + WAIT;
    while !ready() {
        assert!(Instant::now() < until, "timed out");
        thread::sleep(Duration::from_millis(50));
    }
}

fn assert_tree_is_gone(flow: &Flow, meta: &Value) {
    let grandchild = flow.grandchild().unwrap();
    wait_for(|| !pid_is_alive(grandchild));
    let pid = u32::try_from(meta["pid"].as_u64().unwrap()).unwrap();
    assert!(!pid_is_alive(pid));
}

#[test]
fn test_fases_completas() {
    let flow = Flow::new();
    let validation = flow.json(&["validar"]);
    assert_eq!(validation["ok"], true);
    assert_eq!(
        validation["proveedores"],
        json!([{"proveedor": "sim", "habilitado": true, "verificacion": "verificado", "modelos": ["a", "b"]}])
    );
    let capacity = flow.prepare_capacity();
    flow.record(
        "ejecucion",
        json!({"id": "E1", "orquestador_proveedor": "sim", "orquestador_modelo": "a"}),
    );
    let repo = flow.repo();
    let mut plan = Vec::new();
    let mut authors = Vec::new();
    for (id, role, category, files) in [
        ("X1", "exploracion", "investigacion", &[][..]),
        (
            "P1",
            "implementacion",
            "implementacion",
            &["src/Header.tsx"],
        ),
        (
            "P2",
            "implementacion",
            "implementacion",
            &["src/Footer.tsx"],
        ),
        (
            "I1",
            "integracion",
            "implementacion",
            &["src/Header.tsx", "src/Footer.tsx"],
        ),
    ] {
        let task = flow.write(
            &format!("{id}.json"),
            &json!({"id": id, "rol": role, "categorias": [category], "complejidad": 2, "criticidad": "media"})
                .to_string(),
        );
        let selection = flow.json(&[
            "seleccionar",
            "--tarea",
            &task,
            "--capacidad",
            &capacity,
            "--ejecucion",
            "E1",
            "--registrar",
        ]);
        let chosen = &selection["elegido"];
        let model = chosen["modelo"].as_str().unwrap();
        assert!(
            selection["explicacion"]
                .as_str()
                .unwrap()
                .contains("Seleccionado: sim/")
        );
        let assignment = flow.record("asignacion", json!({"ejecucion_id": "E1", "tarea_id": id, "proveedor": chosen["proveedor"],
                                                          "modelo": model, "esfuerzo": chosen["esfuerzo"],
                                                          "adaptador": chosen["adaptador"],
                                                          "seleccion_id": selection["seleccion_id"]}))["asignacion_id"]
            .clone();
        let brief = flow.write(&format!("{id}.md"), &format!("Encargo {id}: ñ\nSALIDA=0"));
        let report = flow.text_path(&format!("{id}.informe.md"));
        let meta_path = flow.text_path(&format!("{id}.meta.json"));
        let target = [
            "--proveedor",
            "sim",
            "--modelo",
            model,
            "--rol",
            role,
            "--repo",
            &repo,
            "--salida",
            &report,
        ];
        let plan_command = flow.json(&[&["comando"][..], &target].concat());
        assert_eq!(
            Path::new(plan_command["argv"][0].as_str().unwrap()),
            fake_worker()
        );
        assert_eq!(
            plan_command["argv"].as_array().unwrap()[1..],
            json!(["--modelo", model, "--salida", report, "--esfuerzo", "alto"])
                .as_array()
                .unwrap()[..]
        );
        assert_eq!(
            (&plan_command["entorno"], &plan_command["stdin"]),
            (&json!({}), &json!("brief"))
        );
        let meta = flow.json(
            &[
                &["lanzar"][..],
                &target,
                &["--brief", &brief, "--meta", &meta_path],
            ]
            .concat(),
        );
        assert_eq!(meta["estado"], "terminado");
        let written = fs::read_to_string(&report).unwrap();
        assert!(
            written.contains(&format!("Modelo: {model} alto")),
            "{written}"
        );
        assert!(written.contains(&format!("Encargo {id}: ñ")), "{written}");
        flow.record("cierre", json!({"asignacion_id": assignment, "estado": meta["estado"],
                                     "codigo_salida": meta["codigo_salida"], "duracion_s": meta["duracion_s"],
                                     "evidencias": [format!("{id}.informe.md")],
                                     "metricas": {"cuota": [{"presupuesto": "sim-plan", "delta_pct": 1, "observado": false}]}}));
        flow.record("evaluacion", json!({"asignacion_id": assignment, "fuente": "objetiva", "confianza": 0.9,
                                         "resultado": "exito", "calidad": 0.9, "pruebas_ok": 4, "pruebas_fallidas": 0}));
        let phase = if role == "implementacion" {
            "pistas"
        } else {
            role
        };
        plan.push(json!({"id": id, "fase": phase, "estado": "terminado", "archivos": files,
                         "solo_lectura": role == "exploracion", "modelo": format!("sim/{model}"), "sesion": id}));
        if role != "exploracion" {
            authors.push(format!("sim/{model}"));
        }
    }

    let integrator = authors.last().unwrap();
    let review = flow.write(
        "R1.json",
        r#"{"id": "R1", "rol": "revision", "categorias": ["revision"], "complejidad": 2, "criticidad": "alta"}"#,
    );
    let selection = flow.json(&[
        "seleccionar",
        "--tarea",
        &review,
        "--capacidad",
        &capacity,
        "--ejecucion",
        "E1",
        "--autores",
        integrator,
    ]);
    let reviewer = format!("sim/{}", selection["elegido"]["modelo"].as_str().unwrap());
    assert_ne!(&reviewer, integrator);
    plan.push(
        json!({"id": "R1", "fase": "revision", "estado": "en_curso", "archivos": [],
                     "solo_lectura": true, "modelo": reviewer, "sesion": "R1"}),
    );
    let plan = flow.write("plan.json", &json!({"tareas": plan}).to_string());
    assert_eq!(flow.json(&["validar-plan", &plan])["errores"], json!([]));

    let stats = flow.json(&["stats", "--json"]);
    assert!(
        stats
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["categoria"] == "implementacion" && row["tareas"].as_u64() >= Some(1))
    );
    let history = flow.json(&["historial", "--json"]);
    let history = history.as_array().unwrap();
    assert_eq!(history.len(), 4);
    assert!(history.iter().all(|row| {
        row["motivo"]
            .as_str()
            .is_some_and(|reason| !reason.is_empty())
    }));
    flow.record("fin-ejecucion", json!({"id": "E1", "estado": "cerrada"}));
}

#[test]
fn test_utf8_y_codigo_de_salida() {
    let flow = Flow::new();
    let (output, meta) = flow.launch("Encargo: ñandú — 漢字\nSALIDA=0", &[]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_eq!(
        (
            &meta["estado"],
            &meta["codigo_salida"],
            &meta["salida_existe"]
        ),
        (&json!("terminado"), &json!(0), &json!(true))
    );
    assert!(flow.report().contains("ñandú — 漢字"));

    let (output, meta) = flow.launch("SALIDA=3", &[]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        (&meta["estado"], &meta["codigo_salida"]),
        (&json!("fallido"), &json!(3))
    );
}

#[test]
fn test_timeout_mata_el_arbol_propio() {
    let flow = Flow::new();
    let assignment = flow.assignment();
    let started = Instant::now();
    let (output, meta) = flow.launch(
        "HIJO\nDORMIR=60",
        &["--timeout", "3", "--asignacion", &assignment],
    );
    assert!(started.elapsed() < WAIT);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(meta["estado"], "timeout");
    assert_eq!(meta["asignacion_id"].to_string(), assignment);
    assert_tree_is_gone(&flow, &meta);
    assert_eq!(flow.last_assignment_state(), "timeout");
}

#[test]
fn test_cancelacion_por_archivo() {
    let flow = Flow::new();
    let assignment = flow.assignment();
    let worker = ChildGuard::new(
        flow.launch_command("HIJO\nDORMIR=60", &["--asignacion", &assignment])
            .spawn()
            .unwrap(),
    );
    wait_for(|| flow.grandchild().is_some());
    let meta_path = flow.text_path("meta.json");
    assert_eq!(
        flow.json(&["cancelar", "--meta", &meta_path]),
        json!({"solicitado": true, "meta": meta_path})
    );
    let output = worker.into_inner().wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(1), "{}", text(&output.stderr));
    let meta: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(meta["estado"], "cancelado");
    assert_eq!(meta["causa_fallo"], "infraestructura");
    assert!(!flow.path("meta.cancelar").exists());
    assert_tree_is_gone(&flow, &meta);
    assert_eq!(flow.last_assignment_state(), "cancelado");
    let row = flow.assignment_row(&assignment);
    assert_eq!(
        (&row[0], &row[1]),
        (&json!("cancelado"), &json!("infraestructura"))
    );
}

#[test]
fn a_cancel_after_the_launch_died_does_not_cancel_the_next_launch() {
    let flow = Flow::new();
    let meta_path = flow.text_path("meta.json");
    assert_eq!(
        flow.json(&["cancelar", "--meta", &meta_path]),
        json!({"solicitado": true, "meta": meta_path})
    );
    let (output, meta) = flow.launch("DORMIR=0.5", &[]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_eq!(meta["estado"], "terminado");
    assert!(!flow.path("meta.cancelar").exists());
}

#[test]
fn test_informe_no_implica_terminado() {
    let flow = Flow::new();
    let (output, meta) = flow.launch("SALIDA=1", &[]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(meta["salida_existe"], true);
    assert_eq!(meta["estado"], "fallido");
}

#[test]
fn simulado_exige_la_variable_de_prueba_y_un_binario_absoluto() {
    let flow = Flow::new();
    let args = [
        "comando",
        "--proveedor",
        "sim",
        "--modelo",
        "a",
        "--rol",
        "implementacion",
        "--repo",
        &flow.repo(),
        "--salida",
        &flow.text_path("informe.md"),
    ];
    let rejected = |mut command: Command, message: &str| {
        let output = command.output().unwrap();
        assert_eq!(output.status.code(), Some(2));
        assert_eq!(text(&output.stderr), format!("error: {message}\n"));
    };
    let mut unguarded = flow.command(&args);
    unguarded.env_remove("ORQUESTADOR_SIMULADO");
    rejected(
        unguarded,
        "el adaptador simulado solo funciona con ORQUESTADOR_SIMULADO=1",
    );
    let mut relative = flow.command(&args);
    relative.env("ORQ_SIMULATED_BIN", "fake-worker.exe");
    rejected(
        relative,
        "ORQ_SIMULATED_BIN debe ser la ruta absoluta del trabajador simulado",
    );

    assert_eq!(
        flow.json(&["comprobar"]),
        json!({"sim": {"simulado": {"ok": true, "version": "simulado"}}})
    );
    let mut unguarded = flow.command(&["comprobar"]);
    unguarded.env_remove("ORQUESTADOR_SIMULADO");
    let output = unguarded.output().unwrap();
    assert!(output.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&output.stdout).unwrap(),
        json!({"sim": {"simulado": {"ok": false, "version": "simulado"}}})
    );
}

#[test]
fn cuota_automatica_del_simulado_lee_su_archivo_o_queda_desconocida() {
    let flow = Flow::new();
    let capacity = flow.prepare_capacity();
    let args = ["cuota", "--proveedor", "sim", "--capacidad", &capacity];
    let mut from_file = flow.command(&args);
    from_file.env("ORQUESTADOR_SIMULADO_CUOTA", fixture("cuota-simulada.json"));
    let output = from_file.output().unwrap();
    assert!(output.status.success(), "{}", text(&output.stderr));
    let reading: Value = serde_json::from_slice(&output.stdout).unwrap();
    let expected: Value =
        serde_json::from_str(&fs::read_to_string(fixture("cuota-simulada.json")).unwrap()).unwrap();
    assert_eq!(reading["lectura"], expected);
    assert_eq!(
        reading["presupuestos"]["sim-plan"],
        json!({"restante_pct": null, "bloqueado": false, "fuente": "manual",
               "hora": "2026-11-05T12:00:00+00:00", "ventanas": []})
    );
    assert_eq!(
        reading["avisos"],
        json!([
            "sim: medidor sim:5h (scope/limit sim) sin presupuesto en proveedores.json: 42 % restante",
            "lectura simulada"
        ])
    );

    let unknown = flow.json(&args);
    assert_eq!(unknown["lectura"]["fuente"], "manual");
    assert_eq!(unknown["lectura"]["proveedor"], "sim");
    assert_eq!(
        unknown["presupuestos"]["sim-plan"]["restante_pct"],
        Value::Null
    );
    assert_eq!(unknown["lectura"]["medidores"], json!([]));
    assert_eq!(
        unknown["lectura"]["avisos"],
        json!(["simulado sin telemetría"])
    );
}

#[test]
fn lanzar_crea_las_carpetas_de_meta_y_salida() {
    let flow = Flow::new();
    let brief = flow.write("brief.md", "SALIDA=0");
    let meta = flow.path("meta ñ").join("T1").join("meta.json");
    let report = flow.path("informes").join("T1.md");
    let output = flow
        .launch_to(
            &brief,
            &meta.display().to_string(),
            &report.display().to_string(),
            &[],
        )
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert!(meta.is_file());
    assert!(report.is_file());
}

#[test]
fn lanzar_nombra_la_carpeta_que_no_puede_crear() {
    let flow = Flow::new();
    let brief = flow.write("brief.md", "SALIDA=0");
    let blocker = flow.path("bloqueo");
    fs::write(&blocker, "").unwrap();
    let meta = blocker.join("meta.json");
    let output = flow
        .launch_to(
            &brief,
            &meta.display().to_string(),
            &flow.text_path("informe.md"),
            &[],
        )
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(output.stdout, b"");
    let stderr = text(&output.stderr);
    assert!(
        stderr.starts_with(&format!(
            "error: no se pudo acceder a {}: ",
            blocker.display()
        )),
        "{stderr}"
    );
    assert!(!flow.path("bloqueo.stdout.log").exists());
}

#[test]
fn un_fallo_antes_de_arrancar_cierra_la_asignacion_lanzada() {
    let flow = Flow::new();
    let assignment = flow.assignment();
    let missing = flow.text_path("no-existe.md");
    let launch = || {
        flow.launch_to(
            &missing,
            &flow.text_path("meta.json"),
            &flow.text_path("informe.md"),
            &["--asignacion", &assignment],
        )
        .output()
        .unwrap()
    };
    let output = launch();
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(output.stdout, b"");
    let stderr = text(&output.stderr);
    assert!(
        stderr.starts_with(&format!("error: no se pudo acceder a {missing}: ")),
        "{stderr}"
    );
    assert_eq!(
        flow.assignment_row(&assignment),
        json!(["fallido", "infraestructura", 0.0, null])
    );
    assert!(!flow.path("meta.json").exists());

    flow.record(
        "cierre",
        json!({"asignacion_id": assignment.parse::<i64>().unwrap(), "estado": "terminado", "duracion_s": 5.0}),
    );
    assert_eq!(launch().status.code(), Some(1));
    assert_eq!(flow.assignment_row(&assignment)[0], "terminado");
}

#[test]
fn un_rechazo_cierra_la_asignacion_lanzada() {
    let flow = Flow::new();
    let assignment = flow.assignment();
    flow.json(&[
        "modelo",
        "banear",
        "--proveedor",
        "sim",
        "--modelo",
        "a",
        "--motivo",
        "pruebas",
    ]);
    let output = flow
        .launch_command("SALIDA=0", &["--asignacion", &assignment])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2), "{}", text(&output.stderr));
    assert_eq!(
        flow.assignment_row(&assignment),
        json!(["fallido", "infraestructura", 0.0, null])
    );
}

#[test]
fn un_fallo_tras_arrancar_no_cierra_la_asignacion() {
    let flow = Flow::new();
    let assignment = flow.assignment();
    rusqlite::Connection::open(flow.path("h.sqlite3"))
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER rechaza_pid BEFORE UPDATE OF pid ON asignaciones \
             BEGIN SELECT RAISE(ABORT, 'pid-rechazado'); END",
        )
        .unwrap();
    let output = flow
        .launch_command("HIJO\nDORMIR=60", &["--asignacion", &assignment])
        .output()
        .unwrap();
    let stderr = text(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("pid-rechazado"), "{stderr}");
    assert_eq!(
        flow.assignment_row(&assignment),
        json!(["lanzado", null, null, null])
    );
    let meta: Value =
        serde_json::from_str(&fs::read_to_string(flow.path("meta.json")).unwrap()).unwrap();
    assert_eq!(meta["estado"], "en_curso");
    let pid = u32::try_from(meta["pid"].as_u64().unwrap()).unwrap();
    assert!(pid > 0);
    wait_for(|| !pid_is_alive(pid));
    assert!(flow.grandchild().is_none());
    assert!(!flow.path("informe.md").exists());
}

#[test]
fn quota_warnings_name_unbudgeted_meters_with_unknown_remaining() {
    let flow = Flow::new();
    let reading = flow.write(
        "cuota.json",
        &json!({
            "proveedor": "sim",
            "fuente": "manual",
            "hora": "2026-11-05T12:00:00+00:00",
            "medidores": [
                {"id": "sim:7d", "scope": null, "limit_id": "sim-7d", "restante_pct": null},
                {"id": "sim:5h", "scope": {"modelo": "a"}, "restante_pct": 42.5}
            ],
            "avisos": []
        })
        .to_string(),
    );
    let mut command = flow.command(&["cuota", "--proveedor", "sim"]);
    command.env("ORQUESTADOR_SIMULADO_CUOTA", reading);
    let output = command.output().unwrap();
    assert!(output.status.success(), "{}", text(&output.stderr));
    let quota: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        quota["avisos"],
        json!([
            "sim: medidor sim:7d (scope/limit sim-7d) sin presupuesto en proveedores.json: restante desconocido",
            r#"sim: medidor sim:5h (scope/limit {"modelo":"a"}) sin presupuesto en proveedores.json: 42.5 % restante"#
        ])
    );
}
