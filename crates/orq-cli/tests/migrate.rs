mod support;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use orq_engine::store::config::{DEFAULT_POLICY, DEFAULT_PROVIDERS};
use orq_engine::store::legacy::{History, SCHEMA_V1, SCHEMA_V2, SCHEMA_V3};
use rusqlite::Connection;
use serde_json::{Value, json};
use tempfile::TempDir;

const PROVIDER: &str = "proveedor";
const MODEL: &str = "modelo";
const BACKUP_NOTICE: &str = "datos anteriores guardados en ";

struct Sandbox {
    dir: TempDir,
}

impl Sandbox {
    fn new() -> Self {
        let sandbox = Self {
            dir: tempfile::tempdir().unwrap(),
        };
        write_config(&sandbox.skill(), DEFAULT_PROVIDERS, DEFAULT_POLICY);
        sandbox
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn skill(&self) -> PathBuf {
        self.path("skill")
    }

    fn installed_clone(&self, home: &str) -> PathBuf {
        self.path("perfil")
            .join(home)
            .join("skills")
            .join("orquestador")
    }

    fn legacy(&self) -> PathBuf {
        self.path("local")
            .join("orquestador")
            .join("historico.sqlite3")
    }

    fn root(&self) -> PathBuf {
        self.path("datos")
    }

    fn command(&self) -> Command {
        let mut command = support::clean_orq_command();
        command
            .env("ORQ_DATA_DIR", self.root())
            .env("USERPROFILE", self.path("perfil"))
            .env("HOME", self.path("perfil"))
            .env("LOCALAPPDATA", self.path("local"));
        command
    }

    fn migrate_from(&self, skill: &Path) -> Command {
        let mut command = self.command();
        command.arg("migrar").arg("--desde").arg(skill);
        command
    }

    fn migrate(&self) -> Command {
        self.migrate_from(&self.skill())
    }

    fn installed(&self) -> BTreeMap<String, Vec<u8>> {
        ["proveedores.json", "politica.json", "historico.sqlite3"]
            .into_iter()
            .filter_map(|name| Some((name.to_owned(), fs::read(self.root().join(name)).ok()?)))
            .collect()
    }

    fn root_marker(&self) -> Option<String> {
        marker(&self.root().join("historico.sqlite3"))
    }

    fn backups(&self) -> usize {
        fs::read_dir(self.root().join("backups"))
            .map(|entries| {
                entries
                    .flatten()
                    .filter(|entry| entry.path().is_dir())
                    .count()
            })
            .unwrap_or(0)
    }
}

fn expect(mut command: Command, code: i32) -> Output {
    let output = command.output().unwrap();
    assert_eq!(
        output.status.code(),
        Some(code),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

fn succeed(command: Command) -> Value {
    serde_json::from_slice(&expect(command, 0).stdout).unwrap()
}

fn fail(command: Command, code: i32) -> String {
    String::from_utf8(expect(command, code).stderr).unwrap()
}

fn write_config(dir: &Path, providers: &str, policy: &str) {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join("proveedores.json"), providers).unwrap();
    fs::write(dir.join("politica.json"), policy).unwrap();
}

fn seed(path: &Path, reason: &str) {
    History::open(path)
        .unwrap()
        .ban_model(PROVIDER, MODEL, "", Some(reason))
        .unwrap();
}

fn seed_schema(path: &Path, version: u8) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let conn = Connection::open(path).unwrap();
    for step in [SCHEMA_V1, SCHEMA_V2, SCHEMA_V3]
        .into_iter()
        .take(usize::from(version))
    {
        conn.execute_batch(step).unwrap();
    }
    conn.pragma_update(None, "user_version", version).unwrap();
    conn.execute(
        "INSERT INTO ejecuciones (id, fecha, orquestador_proveedor, orquestador_modelo) \
         VALUES ('antigua', '2026-11-20T10:00:00+00:00', 'claude', 'opus')",
        [],
    )
    .unwrap();
}

fn marker(path: &Path) -> Option<String> {
    History::open_read(path)
        .unwrap()?
        .ban_reason(PROVIDER, MODEL, "")
        .unwrap()
}

fn listing(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    fs::read_dir(dir)
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            let name = entry.file_name().to_string_lossy().into_owned();
            let bytes = if entry.path().is_file() {
                fs::read(entry.path()).unwrap()
            } else {
                Vec::new()
            };
            (name, bytes)
        })
        .collect()
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    PathBuf::from(format!("{}{suffix}", path.display()))
}

fn compact(text: &str) -> String {
    serde_json::to_string(&serde_json::from_str::<Value>(text).unwrap()).unwrap()
}

fn renamed_provider() -> String {
    let mut providers: Value = serde_json::from_str(DEFAULT_PROVIDERS).unwrap();
    providers["proveedores"][0]["nombre"] = json!("Otro nombre");
    serde_json::to_string_pretty(&providers).unwrap()
}

#[test]
fn clean_migration_installs_the_skill_configuration_and_the_legacy_history() {
    let sandbox = Sandbox::new();
    seed(&sandbox.legacy(), "legado");

    let output = expect(sandbox.migrate(), 0);

    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "{\n  \"ok\": true,\n  \"cambiado\": true,\n  \"avisos\": []\n}\n"
    );
    let installed = sandbox.installed();
    assert_eq!(installed["proveedores.json"], DEFAULT_PROVIDERS.as_bytes());
    assert_eq!(installed["politica.json"], DEFAULT_POLICY.as_bytes());
    assert_eq!(sandbox.root_marker().as_deref(), Some("legado"));
}

#[test]
fn older_schemas_are_migrated_in_staging_without_touching_the_source() {
    for version in [1, 2] {
        let sandbox = Sandbox::new();
        seed_schema(&sandbox.legacy(), version);
        let legacy_dir = sandbox.legacy().parent().unwrap().to_path_buf();
        let before = listing(&legacy_dir);

        let result = succeed(sandbox.migrate());

        assert_eq!(
            result,
            json!({"ok": true, "cambiado": true, "avisos": [format!("histórico migrado del esquema {version} al 3")]})
        );
        assert_eq!(listing(&legacy_dir), before);
        let conn = Connection::open(sandbox.root().join("historico.sqlite3")).unwrap();
        let schema: i64 = conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(schema, 3);
        conn.prepare("SELECT pid FROM asignaciones").unwrap();
        conn.prepare("SELECT estado FROM autorizaciones_modelos")
            .unwrap();
        let id: String = conn
            .query_row("SELECT id FROM ejecuciones", [], |row| row.get(0))
            .unwrap();
        assert_eq!(id, "antigua");
    }
}

#[test]
fn repeated_migration_of_logically_equal_data_changes_nothing() {
    let sandbox = Sandbox::new();
    seed(&sandbox.legacy(), "legado");
    succeed(sandbox.migrate());
    let installed = sandbox.installed();
    let backups = sandbox.backups();
    write_config(
        &sandbox.skill(),
        &compact(DEFAULT_PROVIDERS),
        &DEFAULT_POLICY.replace('\n', "\r\n"),
    );

    let result = succeed(sandbox.migrate());

    assert_eq!(result, json!({"ok": true, "cambiado": false, "avisos": []}));
    assert_eq!(sandbox.installed(), installed);
    assert_eq!(sandbox.backups(), backups);
}

#[test]
fn divergent_installed_clones_stop_before_installing() {
    let sandbox = Sandbox::new();
    seed(&sandbox.legacy(), "legado");
    let claude = sandbox.installed_clone(".claude");
    let agents = sandbox.installed_clone(".agents");
    write_config(&claude, DEFAULT_PROVIDERS, DEFAULT_POLICY);
    write_config(&agents, &renamed_provider(), DEFAULT_POLICY);

    let stderr = fail(sandbox.migrate_from(&claude), 1);

    for path in [&claude, &agents] {
        let file = path.join("proveedores.json").display().to_string();
        assert!(stderr.contains(&file), "{stderr}");
    }
    assert!(sandbox.installed().is_empty());
}

#[test]
fn a_source_that_differs_from_an_installed_clone_stops_before_installing() {
    let sandbox = Sandbox::new();
    seed(&sandbox.legacy(), "legado");
    let agents = sandbox.installed_clone(".agents");
    write_config(&agents, &renamed_provider(), DEFAULT_POLICY);

    let stderr = fail(sandbox.migrate(), 1);

    for path in [sandbox.skill(), agents] {
        let file = path.join("proveedores.json").display().to_string();
        assert!(stderr.contains(&file), "{stderr}");
    }
    assert!(sandbox.installed().is_empty());
}

#[test]
fn clones_that_differ_only_in_formatting_are_accepted() {
    let sandbox = Sandbox::new();
    seed(&sandbox.legacy(), "legado");
    let claude = sandbox.installed_clone(".claude");
    let crlf = DEFAULT_PROVIDERS.replace('\n', "\r\n");
    write_config(&claude, &crlf, DEFAULT_POLICY);
    write_config(
        &sandbox.installed_clone(".agents"),
        &compact(DEFAULT_PROVIDERS),
        &compact(DEFAULT_POLICY),
    );

    let result = succeed(sandbox.migrate_from(&claude));

    assert_eq!(result["cambiado"], true);
    assert_eq!(sandbox.installed()["proveedores.json"], crlf.as_bytes());
}

#[test]
fn skill_local_sqlite_copies_are_ignored_and_reported() {
    let sandbox = Sandbox::new();
    let copy = sandbox.skill().join("historico.sqlite3");
    seed(&copy, "copia de la skill");
    seed(&sandbox.legacy(), "legado");
    let skill = listing(&sandbox.skill());

    let result = succeed(sandbox.migrate());

    assert_eq!(
        result["avisos"],
        json!([format!(
            "se ignora la copia SQLite de la skill {}; el histórico se toma de {}",
            copy.display(),
            sandbox.legacy().display()
        )])
    );
    assert_eq!(sandbox.root_marker().as_deref(), Some("legado"));
    assert_eq!(listing(&sandbox.skill()), skill);
}

#[test]
fn history_source_precedence_is_flag_then_environment_then_local_data() {
    let sandbox = Sandbox::new();
    let flag = sandbox.path("bandera.sqlite3");
    let environment = sandbox.path("entorno.sqlite3");
    seed(&flag, "bandera");
    seed(&environment, "entorno");
    seed(&sandbox.legacy(), "legado");

    let mut command = sandbox.migrate();
    command
        .arg("--historico")
        .arg(&flag)
        .env("ORQUESTADOR_HISTORICO", &environment);
    succeed(command);
    assert_eq!(sandbox.root_marker().as_deref(), Some("bandera"));

    let mut command = sandbox.migrate();
    command
        .arg("--sobrescribir")
        .env("ORQUESTADOR_HISTORICO", &environment);
    succeed(command);
    assert_eq!(sandbox.root_marker().as_deref(), Some("entorno"));

    let mut command = sandbox.migrate();
    command.arg("--sobrescribir");
    succeed(command);
    assert_eq!(sandbox.root_marker().as_deref(), Some("legado"));
}

#[test]
fn a_wal_source_is_snapshotted_without_creating_files_beside_it() {
    let sandbox = Sandbox::new();
    let live = sandbox.path("vivo").join("historico.sqlite3");
    let mut history = History::open(&live).unwrap();
    history
        .ban_model(PROVIDER, MODEL, "", Some("solo en el wal"))
        .unwrap();
    let legacy_dir = sandbox.legacy().parent().unwrap().to_path_buf();
    fs::create_dir_all(&legacy_dir).unwrap();
    for suffix in ["", "-wal"] {
        fs::write(
            with_suffix(&sandbox.legacy(), suffix),
            fs::read(with_suffix(&live, suffix)).unwrap(),
        )
        .unwrap();
    }
    drop(history);
    let before = listing(&legacy_dir);
    assert_eq!(
        before.keys().collect::<Vec<_>>(),
        ["historico.sqlite3", "historico.sqlite3-wal"]
    );
    assert!(!before["historico.sqlite3-wal"].is_empty());

    succeed(sandbox.migrate());

    assert_eq!(listing(&legacy_dir), before);
    assert_eq!(sandbox.root_marker().as_deref(), Some("solo en el wal"));
}

#[test]
fn differing_existing_data_require_overwrite_and_keep_a_backup() {
    let sandbox = Sandbox::new();
    seed(&sandbox.legacy(), "primero");
    succeed(sandbox.migrate());
    fs::remove_file(sandbox.legacy()).unwrap();
    seed(&sandbox.legacy(), "segundo");
    let installed = sandbox.installed();

    let stderr = fail(sandbox.migrate(), 1);

    assert!(stderr.contains("--sobrescribir"), "{stderr}");
    assert_eq!(sandbox.installed(), installed);

    let mut command = sandbox.migrate();
    command.arg("--sobrescribir");
    let result = succeed(command);

    assert_eq!(result["cambiado"], true);
    let notice = result["avisos"][0].as_str().unwrap();
    let backup = PathBuf::from(notice.strip_prefix(BACKUP_NOTICE).unwrap());
    assert_eq!(
        marker(&backup.join("historico.sqlite3")).as_deref(),
        Some("primero")
    );
    assert_eq!(
        fs::read(backup.join("proveedores.json")).unwrap(),
        DEFAULT_PROVIDERS.as_bytes()
    );
    assert_eq!(sandbox.root_marker().as_deref(), Some("segundo"));
}

#[cfg(windows)]
#[test]
fn a_source_held_open_by_a_writer_fails_visibly() {
    let sandbox = Sandbox::new();
    seed(&sandbox.legacy(), "legado");
    let writer = History::open(&sandbox.legacy()).unwrap();

    let stderr = fail(sandbox.migrate(), 1);

    drop(writer);
    assert!(
        stderr.contains("no se puede copiar con seguridad el histórico"),
        "{stderr}"
    );
    assert!(
        stderr.contains(&sandbox.legacy().display().to_string()),
        "{stderr}"
    );
    assert!(sandbox.installed().is_empty());
}

#[test]
fn a_missing_history_source_fails_without_installing() {
    let sandbox = Sandbox::new();

    let stderr = fail(sandbox.migrate(), 1);

    assert!(
        stderr.contains(&sandbox.legacy().display().to_string()),
        "{stderr}"
    );
    assert!(sandbox.installed().is_empty());
}

#[test]
fn an_invalid_skill_configuration_is_rejected() {
    let sandbox = Sandbox::new();
    seed(&sandbox.legacy(), "legado");
    write_config(&sandbox.skill(), "{}", DEFAULT_POLICY);

    fail(sandbox.migrate(), 2);

    assert!(sandbox.installed().is_empty());
}

#[test]
fn path_overrides_are_incompatible_with_migration() {
    let sandbox = Sandbox::new();
    seed(&sandbox.legacy(), "legado");
    for flag in ["--config", "--politica", "--db"] {
        let mut command = sandbox.command();
        command
            .arg(flag)
            .arg(sandbox.path("otro"))
            .arg("migrar")
            .arg("--desde")
            .arg(sandbox.skill());

        let stderr = fail(command, 2);

        assert!(stderr.contains("migrar no admite"), "{stderr}");
    }
    assert!(sandbox.installed().is_empty());
}

#[test]
fn an_interrupted_replacement_is_recovered_before_the_next_command() {
    let sandbox = Sandbox::new();
    seed(&sandbox.legacy(), "primero");
    succeed(sandbox.migrate());
    fs::remove_file(sandbox.legacy()).unwrap();
    seed(&sandbox.legacy(), "segundo");
    let mut command = sandbox.migrate();
    command.arg("--sobrescribir");
    let result = succeed(command);
    let notice = result["avisos"][0].as_str().unwrap();
    let backup = PathBuf::from(notice.strip_prefix(BACKUP_NOTICE).unwrap());
    let intent = sandbox.root().join("backups").join("replace.json");
    let generation = backup.file_name().unwrap().to_str().unwrap();
    fs::write(&intent, json!({"generation": generation}).to_string()).unwrap();
    fs::write(sandbox.root().join("politica.json"), "{").unwrap();

    let mut command = sandbox.command();
    command.arg("validar");
    succeed(command);

    assert!(!intent.exists());
    assert_eq!(
        sandbox.installed()["politica.json"],
        DEFAULT_POLICY.as_bytes()
    );
    assert_eq!(sandbox.root_marker().as_deref(), Some("primero"));
}

#[test]
fn an_interrupted_replacement_with_missing_config_recovers_and_empty_root_creates_no_lock() {
    let empty = Sandbox::new();
    let mut validate_empty = empty.command();
    validate_empty.arg("validar");
    let stderr = fail(validate_empty, 1);
    assert!(
        stderr.starts_with("error: no hay configuración en "),
        "{stderr}"
    );
    assert!(!empty.root().join("data.lock").exists());

    let sandbox = Sandbox::new();
    seed(&sandbox.legacy(), "primero");
    succeed(sandbox.migrate());
    fs::remove_file(sandbox.legacy()).unwrap();
    seed(&sandbox.legacy(), "segundo");
    let mut command = sandbox.migrate();
    command.arg("--sobrescribir");
    let result = succeed(command);
    let notice = result["avisos"][0].as_str().unwrap();
    let backup = PathBuf::from(notice.strip_prefix(BACKUP_NOTICE).unwrap());
    let intent = sandbox.root().join("backups").join("replace.json");
    let generation = backup.file_name().unwrap().to_str().unwrap();
    fs::write(&intent, json!({"generation": generation}).to_string()).unwrap();
    fs::remove_file(sandbox.root().join("proveedores.json")).unwrap();
    fs::remove_file(sandbox.root().join("politica.json")).unwrap();

    let mut command = sandbox.command();
    command.arg("validar");
    let validated = succeed(command);

    assert_eq!(validated["ok"], true);
    assert!(!intent.exists());
    assert_eq!(
        sandbox.installed()["proveedores.json"],
        DEFAULT_PROVIDERS.as_bytes()
    );
    assert_eq!(
        sandbox.installed()["politica.json"],
        DEFAULT_POLICY.as_bytes()
    );
    assert_eq!(sandbox.root_marker().as_deref(), Some("primero"));
}

fn verbatim_upper(path: &Path) -> PathBuf {
    PathBuf::from(format!(r"\\?\{}", path.display()).to_uppercase())
}

fn with_legacy_db(sandbox: &Sandbox, db: &Path) -> Command {
    let mut command = sandbox.command();
    command
        .arg("--config")
        .arg(sandbox.skill().join("proveedores.json"))
        .arg("--politica")
        .arg(sandbox.skill().join("politica.json"))
        .arg("--db")
        .arg(db);
    command
}

#[test]
fn the_legacy_history_is_only_read_even_through_an_alias() {
    let sandbox = Sandbox::new();
    seed(&sandbox.legacy(), "legado");
    let legacy_dir = sandbox.legacy().parent().unwrap().to_path_buf();
    let before = listing(&legacy_dir);
    let alias = verbatim_upper(&sandbox.legacy());

    let mut command = with_legacy_db(&sandbox, &alias);
    command.args(["modelo", "listar", "--json"]);
    let models = succeed(command);

    assert!(models.to_string().contains("legado"), "{models}");
    let mut command = with_legacy_db(&sandbox, &alias);
    command.args(["registrar", "ejecucion", "--datos"]).arg(
        json!({"id": "nueva", "orquestador_proveedor": "claude", "orquestador_modelo": "opus"})
            .to_string(),
    );
    let stderr = fail(command, 2);
    assert!(stderr.contains("es de solo lectura"), "{stderr}");
    assert_eq!(listing(&legacy_dir), before);
}

#[test]
fn an_older_legacy_history_is_not_migrated_in_place() {
    let sandbox = Sandbox::new();
    seed_schema(&sandbox.legacy(), 2);
    let legacy_dir = sandbox.legacy().parent().unwrap().to_path_buf();
    let before = listing(&legacy_dir);

    let mut command = with_legacy_db(&sandbox, &sandbox.legacy());
    command.args(["historial", "--json"]);
    let stderr = fail(command, 2);

    assert!(stderr.contains("tiene el esquema 2"), "{stderr}");
    assert_eq!(listing(&legacy_dir), before);
}

#[test]
fn a_legacy_history_with_pending_wal_is_not_read() {
    let sandbox = Sandbox::new();
    let live = sandbox.path("vivo").join("historico.sqlite3");
    let mut history = History::open(&live).unwrap();
    history
        .ban_model(PROVIDER, MODEL, "", Some("solo en el wal"))
        .unwrap();
    let legacy_dir = sandbox.legacy().parent().unwrap().to_path_buf();
    fs::create_dir_all(&legacy_dir).unwrap();
    for suffix in ["", "-wal"] {
        fs::copy(
            with_suffix(&live, suffix),
            with_suffix(&sandbox.legacy(), suffix),
        )
        .unwrap();
    }
    drop(history);
    let before = listing(&legacy_dir);

    let mut command = with_legacy_db(&sandbox, &sandbox.legacy());
    command.args(["modelo", "listar", "--json"]);
    let stderr = fail(command, 2);

    assert!(stderr.contains("transacciones sin consolidar"), "{stderr}");
    assert_eq!(listing(&legacy_dir), before);
}
