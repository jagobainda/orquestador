use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use orq_core::config::Integration;
use orq_core::event::TEXT_LIMIT;
use serde_json::{Value, json};

use super::{Adapter, REVIEWER, UNSANDBOXED_WORKER, WORKER, parse_models, parse_usage};
use crate::providers::contract::{self, FakeIo, LAUNCH_ID, output, provider_contract};
use crate::providers::{
    AdapterError, CatalogModel, CommandRequest, FileReader, LaunchRequest, LaunchSpec, NativeSpec,
    ObservedRun, ProbeRequest, ProcessSpec, ProviderAdapter, ProviderResource, QuotaSnapshot,
    SessionMetadata, StdinKind, TranscriptLocation, TranscriptSource, WorkerExit, WorkerOutcome,
};

provider_contract!(Adapter);

const STDOUT: &str = include_str!("fixtures/stdout.stream.jsonl");
const DENIED_STDOUT: &str = include_str!("fixtures/denied.stream.jsonl");
const CONVERSATION: &str = "44444444-4444-4444-8444-444444444444";
const HOUR: &str = "2026-12-02T18:00:00+00:00";
const USAGE_ARGS: [&str; 4] = ["-p", "/usage", "--output-format", "json"];

fn cli() -> Integration {
    contract::integration_config("antigravity-cli", "agy")
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn text(path: &Path) -> String {
    path.to_str().unwrap().to_owned()
}

fn skill_home(claude: bool, agents: bool) -> (tempfile::TempDir, Vec<PathBuf>) {
    let dir = tempfile::tempdir().unwrap();
    let mut dirs = Vec::new();
    for (create, root) in [(claude, ".claude"), (agents, ".agents")] {
        if create {
            let path = dir.path().join(root).join("skills");
            std::fs::create_dir_all(&path).unwrap();
            dirs.push(path);
        }
    }
    (dir, dirs)
}

fn launch() -> String {
    format!("launch:{LAUNCH_ID}")
}

#[test]
fn probe_reports_version_failure_and_missing_executable() {
    let version = |result| FakeIo::default().command("agy", &["--version"], result);
    for (fake, expected) in [
        (
            version(Ok(output(0, "1.5.22\n", ""))),
            json!({"ok": true, "version": "1.5.22", "detalle": null}),
        ),
        (
            version(Ok(output(1, "", " sin sesión \n"))),
            json!({"ok": false, "version": null, "detalle": "sin sesión"}),
        ),
        (
            FakeIo::default(),
            json!({"ok": false, "detalle": "no se encuentra 'agy' en PATH"}),
        ),
    ] {
        contract::assert_probe(&Adapter, &cli(), &ProbeRequest::default(), &fake, expected);
    }
}

fn settings(request: &LaunchRequest, file: &str) -> PathBuf {
    request
        .resources_dir
        .join(env!("CARGO_PKG_VERSION"))
        .join("antigravity")
        .join(file)
}

fn base_args(effort: bool) -> Vec<String> {
    let mut args: Vec<String> = [
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--model",
        "modelo-1",
    ]
    .map(String::from)
    .to_vec();
    if effort {
        args.extend(["--effort".into(), "high".into()]);
    }
    args
}

fn add_dirs(dirs: &[&Path]) -> Vec<String> {
    dirs.iter()
        .flat_map(|dir| ["--add-dir".into(), text(dir)])
        .collect()
}

fn spec(args: Vec<String>, resources: Vec<ProviderResource>) -> ProcessSpec {
    ProcessSpec {
        args,
        stdin: StdinKind::StreamJson,
        resources,
        ..contract::process_spec("agy")
    }
}

#[test]
fn launch_writes_with_sandbox_and_worker_settings_and_reviews_with_reviewer_settings() {
    let (home_dir, skills) = skill_home(true, true);
    let fake = FakeIo::default().home(home_dir.path());
    let brief = "Bloque común ñ \"citado\"\n\nPista 1\t\\";
    let input = format!(
        "{{\"event\": \"user\", \"message\": {{\"content\": {}}}}}\n",
        "\"Bloque común ñ \\\"citado\\\"\\n\\nPista 1\\t\\\\\""
    );
    for (read_only, (file, bytes)) in [(false, WORKER), (true, REVIEWER)] {
        let request = contract::launch_request(read_only);
        let path = settings(&request, file);
        let mut args = base_args(true);
        if !read_only {
            args.extend(["--mode", "accept-edits", "--sandbox"].map(String::from));
        }
        args.extend(["--settings".into(), text(&path)]);
        args.push("--disable-slash-commands".into());
        args.extend(add_dirs(&[
            request.scratch.as_ref().unwrap(),
            &skills[0],
            &skills[1],
        ]));
        let expected = spec(args, vec![ProviderResource { path, bytes }]);
        contract::assert_process_launch(
            &Adapter,
            &cli(),
            &request,
            &fake,
            brief,
            &expected,
            input.as_bytes(),
        );
        let payload: Value = serde_json::from_slice(
            &Adapter
                .input(&LaunchSpec::Process(expected), brief)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(
            payload,
            json!({"event": "user", "message": {"content": brief}})
        );
    }
    assert!(fake.commands_run().is_empty());
}

#[test]
fn launch_without_sandbox_disables_paid_credits_and_deduplicates_directories() {
    let input = b"{\"event\": \"user\", \"message\": {\"content\": \"x\"}}\n";
    let (home_dir, skills) = skill_home(true, true);
    let fake = FakeIo::default().home(home_dir.path());
    let base = contract::launch_request(false);
    let extra = base.project.join("crates");
    let request = LaunchRequest {
        effort: Some(String::new()),
        unsandboxed_authorized: true,
        extra_dirs: vec![
            extra.clone(),
            skills[0].clone(),
            skills[1].clone(),
            PathBuf::new(),
            base.scratch.clone().unwrap().join("."),
        ],
        ..base
    };
    let (file, bytes) = UNSANDBOXED_WORKER;
    let path = settings(&request, file);
    let mut args = base_args(false);
    args.push("--dangerously-skip-permissions".into());
    args.extend(["--settings".into(), text(&path)]);
    args.push("--disable-slash-commands".into());
    args.extend(add_dirs(&[
        request.scratch.as_ref().unwrap(),
        &skills[0],
        &skills[1],
        &extra,
    ]));
    contract::assert_process_launch(
        &Adapter,
        &cli(),
        &request,
        &fake,
        "x",
        &spec(
            args,
            vec![ProviderResource {
                path: path.clone(),
                bytes,
            }],
        ),
        input,
    );
    let read_only = LaunchRequest {
        scratch: None,
        unsandboxed_authorized: true,
        ..contract::launch_request(true)
    };
    let (file, bytes) = REVIEWER;
    let path = settings(&read_only, file);
    let mut args = base_args(true);
    args.extend(["--settings".into(), text(&path)]);
    args.push("--disable-slash-commands".into());
    args.extend(add_dirs(&[&skills[0], &skills[1]]));
    contract::assert_process_launch(
        &Adapter,
        &cli(),
        &read_only,
        &fake,
        "x",
        &spec(
            args,
            vec![ProviderResource {
                path: path.clone(),
                bytes,
            }],
        ),
        input,
    );

    let (empty_home, _) = skill_home(false, false);
    let mut args = base_args(true);
    args.extend(["--settings".into(), text(&path)]);
    args.push("--disable-slash-commands".into());
    contract::assert_process_launch(
        &Adapter,
        &cli(),
        &read_only,
        &FakeIo::default().home(empty_home.path()),
        "x",
        &spec(
            args.clone(),
            vec![ProviderResource {
                path: path.clone(),
                bytes,
            }],
        ),
        input,
    );
    contract::assert_process_launch(
        &Adapter,
        &cli(),
        &read_only,
        &FakeIo::default(),
        "x",
        &spec(
            args,
            vec![ProviderResource {
                path: path.clone(),
                bytes,
            }],
        ),
        input,
    );
}

#[test]
fn provider_contract_read_only_launch_adds_existing_rust_sources() {
    let (home, skills) = skill_home(true, true);
    let cargo_home = home.path().join(".cargo");
    let sysroot = home
        .path()
        .join(".rustup")
        .join("toolchains")
        .join("fixture");
    let rust_sources = sysroot.join("lib").join("rustlib").join("src");
    let cargo_sources = cargo_home.join("registry").join("src");
    write(&cargo_home.join("credentials.toml"), "fixture = true");
    let mut request = LaunchRequest {
        project: home.path().join("repo"),
        extra_dirs: vec![home.path().join("sibling")],
        ..contract::launch_request(true)
    };
    let manifest = request.project.join("Cargo.toml");
    write(&manifest, "[workspace]\n");
    let fake = FakeIo::default().home(home.path()).command(
        "rustc",
        &["--print", "sysroot"],
        Ok(output(0, &format!("{}/./\r\n", text(&sysroot)), "")),
    );

    let check = |request: &LaunchRequest, sources: &[&Path]| {
        let (file, bytes) = if request.read_only { REVIEWER } else { WORKER };
        let path = settings(request, file);
        let mut args = base_args(true);
        if !request.read_only {
            args.extend(["--mode", "accept-edits", "--sandbox"].map(String::from));
        }
        args.extend(["--settings".into(), text(&path)]);
        args.push("--disable-slash-commands".into());
        let mut dirs = vec![
            request.scratch.as_deref().unwrap(),
            skills[0].as_path(),
            skills[1].as_path(),
        ];
        dirs.extend_from_slice(sources);
        dirs.push(request.extra_dirs[0].as_path());
        args.extend(add_dirs(&dirs));
        contract::assert_process_launch(
            &Adapter,
            &cli(),
            request,
            &fake,
            "x",
            &spec(args, vec![ProviderResource { path, bytes }]),
            b"{\"event\": \"user\", \"message\": {\"content\": \"x\"}}\n",
        );
    };

    check(&request, &[]);
    std::fs::create_dir_all(&rust_sources).unwrap();
    std::fs::create_dir_all(&cargo_sources).unwrap();
    request.extra_dirs.push(cargo_sources.clone());
    check(&request, &[&rust_sources, &cargo_sources]);

    request.extra_dirs.pop();
    request.read_only = false;
    check(&request, &[]);
    request.read_only = true;
    request.project = home.path().join("sibling");
    std::fs::create_dir_all(request.project.join("Cargo.toml")).unwrap();
    check(&request, &[]);
    assert_eq!(fake.commands_run().len(), 2);
    for probe in fake.commands_run() {
        assert_eq!(
            probe,
            CommandRequest {
                executable: "rustc".into(),
                args: vec!["--print".into(), "sysroot".into()],
                timeout: Duration::from_secs(5),
                cwd: Some(manifest.parent().unwrap().to_owned()),
                env: vec![("RUSTUP_AUTO_INSTALL".into(), "0".into())],
                ..CommandRequest::default()
            }
        );
    }
}

#[derive(Default)]
struct ToolchainFiles {
    canonical_paths: HashMap<PathBuf, PathBuf>,
    lookups: Mutex<Vec<PathBuf>>,
}

impl FileReader for ToolchainFiles {
    fn read(&self, _: &Path, _: u64) -> Result<Vec<u8>, AdapterError> {
        unreachable!()
    }

    fn find(&self, _: &Path, _: &str, _: usize) -> Result<Vec<PathBuf>, AdapterError> {
        unreachable!()
    }

    fn exists(&self, _: &Path) -> bool {
        unreachable!()
    }

    fn is_file(&self, path: &Path) -> bool {
        path.ends_with("Cargo.toml")
    }

    fn is_dir(&self, path: &Path) -> bool {
        self.lookups.lock().unwrap().push(path.to_owned());
        self.canonical_paths.contains_key(path)
    }

    fn canonicalize(&self, path: &Path) -> Option<PathBuf> {
        self.lookups.lock().unwrap().push(path.to_owned());
        self.canonical_paths.get(path).cloned()
    }

    fn open_immutable_sqlite(&self, _: &Path) -> Result<rusqlite::Connection, AdapterError> {
        unreachable!()
    }
}

fn toolchain_args(cargo_home: &str, sysroot: &str, files: Arc<ToolchainFiles>) -> Vec<String> {
    let request = LaunchRequest {
        scratch: None,
        ..contract::launch_request(true)
    };
    let mut io = FakeIo::default()
        .var("CARGO_HOME", cargo_home)
        .command("rustc", &["--print", "sysroot"], Ok(output(0, sysroot, "")))
        .io();
    io.files = files;
    let LaunchSpec::Process(spec) = Adapter.command(&cli(), &request, &io).unwrap() else {
        panic!("expected process");
    };
    spec.args
}

#[test]
fn provider_contract_relative_cargo_home_is_ignored_before_filesystem_access() {
    let files = Arc::new(ToolchainFiles::default());
    let args = toolchain_args("relative-cargo-home", "", files.clone());
    assert!(!args.iter().any(|arg| arg == "--add-dir"), "{args:?}");
    assert!(
        files.lookups.lock().unwrap().is_empty(),
        "relative CARGO_HOME was probed"
    );
}

#[cfg(windows)]
#[test]
fn provider_contract_nonlocal_toolchain_roots_are_ignored_before_filesystem_access() {
    let roots = [
        r"\\fixture\share",
        r"//fixture/share",
        r"\\?\UNC\fixture\share",
        r"\\.\C:\fixture",
    ];
    let mut probed = Vec::new();
    for root in roots {
        let files = Arc::new(ToolchainFiles::default());
        let args = toolchain_args(root, root, files.clone());
        assert!(!args.iter().any(|arg| arg == "--add-dir"), "{args:?}");
        probed.extend(files.lookups.lock().unwrap().iter().cloned());
    }
    assert!(probed.is_empty(), "nonlocal roots were probed: {probed:?}");
}

#[test]
fn provider_contract_parent_components_in_toolchain_roots_are_ignored_before_filesystem_access() {
    let root = tempfile::tempdir().unwrap();
    let escaped = root.path().join("elsewhere").join("..");
    let files = Arc::new(ToolchainFiles::default());
    let args = toolchain_args(&text(&escaped), &text(&escaped), files.clone());
    assert!(!args.iter().any(|arg| arg == "--add-dir"), "{args:?}");
    assert!(
        files.lookups.lock().unwrap().is_empty(),
        "root with .. was probed"
    );
}

#[test]
fn provider_contract_redirected_rust_sources_are_absent_from_argv() {
    let temp = tempfile::tempdir().unwrap();
    let cargo_home = temp.path().join(".cargo");
    let sysroot = temp.path().join("toolchain");
    let cargo_sources = cargo_home.join("registry").join("src");
    let rust_sources = sysroot.join("lib").join("rustlib").join("src");
    let files = Arc::new(ToolchainFiles {
        canonical_paths: HashMap::from([
            (cargo_home.clone(), cargo_home.clone()),
            (sysroot.clone(), sysroot.clone()),
            (cargo_sources.clone(), cargo_home.clone()),
            (rust_sources.clone(), cargo_home.clone()),
        ]),
        ..ToolchainFiles::default()
    });

    let args = toolchain_args(&text(&cargo_home), &text(&sysroot), files.clone());
    assert!(!args.iter().any(|arg| arg == "--add-dir"), "{args:?}");
    assert_eq!(
        *files.lookups.lock().unwrap(),
        [sysroot, rust_sources, cargo_home, cargo_sources]
    );
}

#[cfg(windows)]
#[test]
fn provider_contract_toolchain_base_resolved_to_unc_is_absent_from_argv() {
    let temp = tempfile::tempdir().unwrap();
    let cargo_home = temp.path().join(".cargo");
    let cargo_sources = cargo_home.join("registry").join("src");
    let remote = PathBuf::from(r"\\?\UNC\fixture\share");
    let files = Arc::new(ToolchainFiles {
        canonical_paths: HashMap::from([
            (cargo_home.clone(), remote.clone()),
            (cargo_sources, remote.join("registry").join("src")),
        ]),
        ..ToolchainFiles::default()
    });

    let args = toolchain_args(&text(&cargo_home), "", files.clone());
    assert!(!args.iter().any(|arg| arg == "--add-dir"), "{args:?}");
    assert_eq!(*files.lookups.lock().unwrap(), [cargo_home]);
}

#[test]
fn provider_contract_read_only_launch_uses_cargo_home_when_rustc_is_unavailable() {
    let (home, _) = skill_home(false, false);
    let cargo_home = home.path().join("custom cargo home");
    let cargo_sources = cargo_home.join("registry").join("src");
    std::fs::create_dir_all(&cargo_sources).unwrap();
    std::fs::create_dir_all(home.path().join(".cargo/registry/src")).unwrap();
    let request = LaunchRequest {
        project: home.path().join("repo"),
        scratch: None,
        ..contract::launch_request(true)
    };
    write(&request.project.join("Cargo.toml"), "[workspace]\n");
    let fake = FakeIo::default()
        .home(home.path())
        .var("CARGO_HOME", &text(&cargo_home));
    let (file, bytes) = REVIEWER;
    let path = settings(&request, file);
    let mut args = base_args(true);
    args.extend(["--settings".into(), text(&path)]);
    args.push("--disable-slash-commands".into());
    args.extend(add_dirs(&[&cargo_sources]));
    contract::assert_process_launch(
        &Adapter,
        &cli(),
        &request,
        &fake,
        "x",
        &spec(args, vec![ProviderResource { path, bytes }]),
        b"{\"event\": \"user\", \"message\": {\"content\": \"x\"}}\n",
    );
    assert_eq!(fake.commands_run().len(), 1);
}

#[test]
fn launch_without_executable_fails_and_native_input_is_unsupported() {
    let request = contract::launch_request(false);
    let mut unconfigured = cli();
    unconfigured.ejecutable = None;
    assert!(matches!(
        Adapter.command(&unconfigured, &request, &FakeIo::default().io()),
        Err(AdapterError::InvalidRequest(_))
    ));
    let native = LaunchSpec::Native(NativeSpec {
        tool: "Agent".into(),
        model: "modelo-1".into(),
        effort: None,
        note: String::new(),
    });
    assert_eq!(
        Adapter.input(&native, "brief"),
        Err(AdapterError::Unsupported)
    );
}

#[test]
fn embedded_settings_keep_credits_off_and_deny_reviewer_writes() {
    let worker: Value = serde_json::from_slice(WORKER.1).unwrap();
    assert_eq!(worker["useG1Credits"], false);
    assert_eq!(worker["enableTerminalSandbox"], true);
    let unsandboxed: Value = serde_json::from_slice(UNSANDBOXED_WORKER.1).unwrap();
    assert_eq!(
        unsandboxed,
        json!({
            "artifactReviewPolicy": "always-proceed",
            "disableSlashCommands": true,
            "useG1Credits": false,
        }),
    );
    let reviewer: Value = serde_json::from_slice(REVIEWER.1).unwrap();
    assert_eq!(reviewer["useG1Credits"], false);
    let denied = reviewer["permissions"]["deny"].as_array().unwrap();
    for rule in [
        "write_file(*)",
        "command(*)",
        "read_url(*)",
        "execute_url(*)",
        "mcp(*)",
    ] {
        assert!(denied.contains(&json!(rule)), "{rule}");
    }
}

fn model(id: &str, name: &str, efforts: &[&str]) -> CatalogModel {
    CatalogModel {
        id: id.into(),
        name: name.into(),
        efforts: efforts.iter().map(|effort| effort.to_string()).collect(),
        is_default: None,
        default_effort: None,
    }
}

#[test]
fn catalog_groups_effort_slugs_into_base_models() {
    let stdout = [
        "Fetching available models...",
        "gemini-4-neon-high\tGemini 4 Neon (High)",
        "gemini-4-neon-xhigh\tGemini 4 Neon (XHigh)",
        "gemini-4-neon-low\tGemini 4 Neon (Low)",
        "gemini-4-neon-medium\tGemini 4 Neon (Medium)",
        "gemini-4-neon-high\tGemini 4 Neon (High)",
        "gemini-pro-orchestrator-neon\tOrchestrator (Neon)",
        "claude-opus-5-5-high\tClaude Opus 5.5 (High)",
        "claude-opus-5-5-low\tClaude Opus 5.5 (Low)",
        "sin-etiqueta	",
        "-invalido\tNo",
        "solo-max\tSolo (MAX)",
        "vacio-low\t ",
        "parentesis-high\t(High)",
    ]
    .join("\n");
    let expected = vec![
        model(
            "gemini-4-neon",
            "Gemini 4 Neon",
            &["low", "medium", "high", "xhigh"],
        ),
        model("gemini-pro-orchestrator-neon", "Orchestrator (Neon)", &[]),
        model("claude-opus-5-5", "Claude Opus 5.5", &["low", "high"]),
        model("sin-etiqueta", "sin-etiqueta", &[]),
        model("solo", "Solo", &["max"]),
        model("vacio", "vacio", &["low"]),
        model("parentesis", "(High)", &["high"]),
    ];
    assert_eq!(parse_models(&stdout), expected);
    assert_eq!(
        serde_json::to_value(&expected[0]).unwrap(),
        json!({"id": "gemini-4-neon", "nombre": "Gemini 4 Neon", "esfuerzos": ["low", "medium", "high", "xhigh"]})
    );
    let fake = FakeIo::default().command("agy", &["models"], Ok(output(0, &stdout, "")));
    contract::assert_catalog(&Adapter, &cli(), &fake, Ok(Some(expected)));
    assert_eq!(
        fake.commands_run(),
        [CommandRequest {
            executable: "agy".into(),
            args: vec!["models".into()],
            timeout: Duration::from_secs(60),
            ..CommandRequest::default()
        }]
    );
}

#[test]
fn catalog_failures_are_typed_errors() {
    let long = "e".repeat(400);
    let failed =
        FakeIo::default().command("agy", &["models"], Ok(output(3, "", &format!(" {long} "))));
    contract::assert_catalog(
        &Adapter,
        &cli(),
        &failed,
        Err(AdapterError::Unavailable(format!(
            "agy models falló (rc 3): {}",
            &long[..300]
        ))),
    );
    contract::assert_catalog(
        &Adapter,
        &cli(),
        &FakeIo::default(),
        Err(AdapterError::Unavailable(
            "no se encuentra 'agy' en PATH".into(),
        )),
    );
}

fn snapshot(meters: Value, warnings: &[&str]) -> Value {
    json!({"proveedor": "antigravity", "fuente": "antigravity-usage", "hora": HOUR, "medidores": meters, "avisos": warnings})
}

fn usage(stdout: &str) -> Value {
    serde_json::to_value(parse_usage(stdout, HOUR.into())).unwrap()
}

#[test]
fn quota_reads_every_group_and_window_without_a_turn() {
    let body = json!({
        "conversation_id": "", "status": "SUCCESS", "num_turns": 0,
        "command": {"name": "usage", "data": {"groups": [
            {"name": "Gemini Models", "buckets": [
                {"id": "gemini-weekly", "window": "weekly", "remaining_fraction": 0.985, "reset_time": "2026-11-28T10:08:08Z"},
                {"id": "gemini-5h", "window": "5h", "remaining_fraction": 0.62, "reset_time": "2026-11-21T15:08:08Z"}]},
            {"name": "Gemini 4 Argon", "buckets": [
                {"id": "gemini-argon-wtu-weekly", "window": "weekly", "remaining_fraction": 0.85, "reset_time": "2026-11-28T10:42:28Z"}]},
            {"name": "Claude and GPT models", "buckets": [
                {"id": "3p-weekly", "window": "weekly", "remaining_fraction": 1.0, "reset_time": "2026-11-28T10:42:28Z"}]},
            {"name": "Nuevo Grupo Experimental", "buckets": [
                {"id": "exp-5h", "window": "5h", "remaining_fraction": 0.4, "reset_time": "2026-11-21T15:08:08Z"}]}
        ]}}
    });
    let stdout = format!("Cargando...\n{{\"status\":\"RUNNING\"}}\n{body}\n");
    let fake = FakeIo::default().command("agy", &USAGE_ARGS, Ok(output(0, &stdout, "")));
    let meter = |id: &str,
                 limit: &str,
                 name: &str,
                 minutes: u64,
                 used: f64,
                 left: f64,
                 reset: &str| {
        json!({"id": id, "limit_id": limit, "nombre": name, "duracion_min": minutes, "consumido_pct": used, "restante_pct": left, "reset": reset, "bloqueado": false})
    };
    let expected = snapshot(
        json!([
            meter(
                "gemini-weekly",
                "gemini-models",
                "Gemini Models",
                10080,
                1.5,
                98.5,
                "2026-11-28T10:08:08Z"
            ),
            meter(
                "gemini-5h",
                "gemini-models",
                "Gemini Models",
                300,
                38.0,
                62.0,
                "2026-11-21T15:08:08Z"
            ),
            meter(
                "gemini-argon-wtu-weekly",
                "gemini-4-argon",
                "Gemini 4 Argon",
                10080,
                15.0,
                85.0,
                "2026-11-28T10:42:28Z"
            ),
            meter(
                "3p-weekly",
                "claude-and-gpt-models",
                "Claude and GPT models",
                10080,
                0.0,
                100.0,
                "2026-11-28T10:42:28Z"
            ),
            meter(
                "exp-5h",
                "nuevo-grupo-experimental",
                "Nuevo Grupo Experimental",
                300,
                60.0,
                40.0,
                "2026-11-21T15:08:08Z"
            )
        ]),
        &[],
    );
    let expected: QuotaSnapshot = serde_json::from_value(expected).unwrap();
    contract::assert_quota(&Adapter, &cli(), &fake, Ok(Some(expected.clone())));
    assert_eq!(
        serde_json::to_string(&expected.meters[3]).unwrap(),
        r#"{"id":"3p-weekly","limit_id":"claude-and-gpt-models","nombre":"Claude and GPT models","duracion_min":10080,"consumido_pct":0.0,"restante_pct":100.0,"reset":"2026-11-28T10:42:28Z","bloqueado":false}"#
    );
    assert_eq!(
        fake.commands_run(),
        [CommandRequest {
            executable: "agy".into(),
            args: USAGE_ARGS.map(String::from).to_vec(),
            timeout: Duration::from_secs(60),
            ..CommandRequest::default()
        }]
    );
}

#[test]
fn quota_parser_keeps_warnings_slugs_and_clamps() {
    let unknown =
        "sin respuesta JSON de agy -p /usage: tratar la cuota como desconocida, no como libre";
    let no_groups = "sin grupos de cuota en agy -p /usage: no prueba capacidad ilimitada";
    let empty = "respuesta de uso de Antigravity sin ventanas reconocibles: cuota desconocida";
    for (stdout, warning) in [
        (String::new(), unknown.to_owned()),
        ("[1]\n{\"otro\":1}\nno json".into(), unknown.into()),
        (json!({"status": "ERROR", "error": "auth"}).to_string(), "agy -p /usage devolvió status=ERROR: cuota desconocida".into()),
        (json!({"command": {}}).to_string(), "agy -p /usage devolvió status=null: cuota desconocida".into()),
        (json!({"status": true}).to_string(), "agy -p /usage devolvió status=true: cuota desconocida".into()),
        (json!({"status": "SUCCESS", "command": {"name": "otro", "data": {"groups": [{}]}}}).to_string(), no_groups.into()),
        (json!({"status": "SUCCESS", "command": {"name": "usage", "data": {"groups": []}}}).to_string(), no_groups.into()),
        (json!({"status": "SUCCESS", "command": null}).to_string(), no_groups.into()),
        (json!({"status": "SUCCESS", "command": {"name": "usage", "data": {"groups": {"a": 1}}}}).to_string(), no_groups.into()),
        (json!({"status": "SUCCESS", "command": {"name": "usage", "data": {"groups": [
            1, {"name": "X", "buckets": [true, {"remaining_fraction": true}, {"remaining_fraction": "0.5"}, {}]}
        ]}}}).to_string(), empty.into()),
    ] {
        assert_eq!(usage(&stdout), snapshot(json!([]), &[&warning]), "{stdout}");
    }
    let groups = json!({"status": "SUCCESS", "command": {"name": "usage", "data": {"groups": [
        {"name": "¡¡¡", "buckets": [{"remaining_fraction": 1.7, "window": "monthly"}, {"remaining_fraction": -0.2, "id": "", "window": 7}]},
        {"buckets": [{"remaining_fraction": 0, "window": null, "reset_time": "2026-12-03T00:00:00Z"}]},
        {"name": "  Mixto__Grupo 2 ", "buckets": [{"id": "m", "remaining_fraction": 0.3333}]}
    ]}}});
    assert_eq!(
        usage(&groups.to_string())["medidores"],
        json!([
            {"id": "antigravity:monthly", "limit_id": "antigravity", "nombre": "¡¡¡", "duracion_min": null, "consumido_pct": 0.0, "restante_pct": 100.0, "reset": null, "bloqueado": false, "sin_empezar": true},
            {"id": "antigravity:7", "limit_id": "antigravity", "nombre": "¡¡¡", "duracion_min": null, "consumido_pct": 100.0, "restante_pct": 0.0, "reset": null, "bloqueado": true},
            {"id": "antigravity:ventana", "limit_id": "antigravity", "nombre": null, "duracion_min": null, "consumido_pct": 100.0, "restante_pct": 0.0, "reset": "2026-12-03T00:00:00Z", "bloqueado": true},
            {"id": "m", "limit_id": "mixto-grupo-2", "nombre": "  Mixto__Grupo 2 ", "duracion_min": null, "consumido_pct": 66.7, "restante_pct": 33.3, "reset": null, "bloqueado": false}
        ])
    );
}

#[test]
fn quota_deadline_is_unknown_and_missing_executable_is_an_error() {
    let fake = FakeIo::default().command(
        "agy",
        &USAGE_ARGS,
        Err(AdapterError::Timeout("sin respuesta en 60 s".into())),
    );
    contract::assert_unknown_quota(&Adapter, &cli(), &fake);
    let expected = serde_json::from_value(snapshot(
        json!([]),
        &["agy -p /usage: sin respuesta en 60 s; tratar la cuota como desconocida, no como libre"],
    ))
    .unwrap();
    contract::assert_quota(&Adapter, &cli(), &fake, Ok(Some(expected)));
    contract::assert_unknown_quota(
        &Adapter,
        &cli(),
        &FakeIo::default().command("agy", &USAGE_ARGS, Ok(output(1, "", "fallo"))),
    );
    contract::assert_quota(
        &Adapter,
        &cli(),
        &FakeIo::default(),
        Err(AdapterError::Unavailable(
            "no se encuentra 'agy' en PATH".into(),
        )),
    );
}

fn stream(events: &[Value]) -> String {
    events.iter().map(|event| format!("{event}\n")).collect()
}

fn metadata(value: Value) -> Result<Option<SessionMetadata>, AdapterError> {
    Ok(Some(SessionMetadata(value.as_object().unwrap().clone())))
}

#[test]
fn metadata_and_final_report_follow_the_stream() {
    let dir = tempfile::tempdir().unwrap();
    let run = contract::observed_run(dir.path(), "antigravity-cli");
    let fake = FakeIo::default();
    write(
        &run.stdout,
        &stream(&[
            json!({"event": "init", "conversation_id": "conv-1", "init": {"model": "gemini-4-neon", "permission_mode": "request-review"}}),
            json!({"event": "result", "result": {
                "conversation_id": "conv-1", "status": "SUCCESS", "response": "Hallazgo: b.py:12\n", "num_turns": 1,
                "usage": {"input_tokens": 500, "output_tokens": 40, "thinking_tokens": 10, "cache_read_tokens": 200, "total_tokens": 540}}}),
        ]),
    );
    contract::assert_metadata(
        &Adapter,
        &run,
        &fake,
        metadata(json!({
            "sesion": "conv-1",
            "modelo": "gemini-4-neon",
            "modo_permisos": "request-review",
            "estado_resultado": "SUCCESS",
            "turnos": 1,
            "tokens": {"entrada": 500, "salida": 40, "pensamiento": 10, "cache_leida": 200, "total": 540},
            "nota_tokens": "tokens de ejecución, no porcentaje de cuota"
        })),
    );
    contract::assert_final_report(
        &Adapter,
        &run,
        &fake,
        Ok(Some("Hallazgo: b.py:12\n".into())),
    );
    write(&run.stdout, STDOUT);
    contract::assert_metadata(
        &Adapter,
        &run,
        &fake,
        metadata(json!({
            "sesion": CONVERSATION,
            "modelo": "agy-demo",
            "modo_permisos": "request-review",
            "estado_resultado": "SUCCESS",
            "turnos": 1,
            "tokens": {"entrada": 12, "salida": 5, "pensamiento": 1, "cache_leida": 0, "total": 17},
            "nota_tokens": "tokens de ejecución, no porcentaje de cuota"
        })),
    );
    contract::assert_final_report(&Adapter, &run, &fake, Ok(Some("Hola, listo.".into())));
}

#[test]
fn metadata_tolerates_partial_events_and_missing_logs() {
    let dir = tempfile::tempdir().unwrap();
    let run = contract::observed_run(dir.path(), "antigravity-cli");
    let fake = FakeIo::default();
    write(
        &run.stdout,
        &format!(
            "{}no json\n42\n{}",
            stream(&[
                json!({"event": "init", "conversation_id": "", "init": {"agent": "revisor", "model": ""}}),
                json!({"event": "result", "result": "texto"}),
            ]),
            stream(&[
                json!({"event": "result", "denied_actions": [{"tool": "write_file"}], "result": {
                    "status": "ERROR", "error": "Permission denied", "num_turns": 0, "response": "  ",
                    "usage": {"input_tokens": null}}}),
                json!({"event": "result", "result": {"response": ["no es texto"], "denied_actions": []}}),
            ])
        ),
    );
    contract::assert_metadata(
        &Adapter,
        &run,
        &fake,
        metadata(json!({
            "agente": "revisor",
            "estado_resultado": "ERROR",
            "error": "Permission denied",
            "turnos": 0,
            "acciones_denegadas": [{"tool": "write_file"}]
        })),
    );
    contract::assert_final_report(&Adapter, &run, &fake, Ok(None));
    write(&run.stdout, "{\"event\":\"step_update\"}\n");
    contract::assert_metadata(&Adapter, &run, &fake, Ok(None));
    std::fs::remove_file(&run.stdout).unwrap();
    assert!(matches!(
        Adapter.metadata(&run, &fake.io()),
        Err(AdapterError::Unavailable(_))
    ));
    assert!(matches!(
        Adapter.final_report(&run, &fake.io()),
        Err(AdapterError::Unavailable(_))
    ));
}

#[test]
fn metadata_explains_denied_actions_on_an_empty_response() {
    let dir = tempfile::tempdir().unwrap();
    let run = contract::observed_run(dir.path(), "antigravity-cli");
    let fake = FakeIo::default();
    write(&run.stdout, DENIED_STDOUT);
    write(&run.stderr, "AGY_ERROR: cuota de un intento anterior\n");
    let denied = json!([{"action": "read_file", "display_name": "ReadFile"}]);
    let error = r"permiso denegado en modo headless: read_file (C:\fixture\skills\always\SKILL.md)";
    contract::assert_metadata(
        &Adapter,
        &run,
        &fake,
        metadata(json!({
            "sesion": CONVERSATION,
            "estado_resultado": "SUCCESS",
            "acciones_denegadas": denied,
            "error": error
        })),
    );
    contract::assert_final_report(&Adapter, &run, &fake, Ok(None));

    let mut entries: Vec<Value> = DENIED_STDOUT
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    entries[1]["result"]["response"] = json!("Hallazgo sintético");
    write(&run.stdout, &stream(&entries));
    write(
        &run.stderr,
        "jetski: permission denied for a fixture file\n",
    );
    contract::assert_metadata(
        &Adapter,
        &run,
        &fake,
        metadata(json!({
            "sesion": CONVERSATION,
            "estado_resultado": "SUCCESS",
            "acciones_denegadas": denied
        })),
    );

    entries[1]["result"]["response"] = json!(" \t");
    entries[1]["result"]
        .as_object_mut()
        .unwrap()
        .remove("denied_actions");
    let actions = json!([denied[0], {"action": "write_file"}]);
    entries[1]["denied_actions"] = actions.clone();
    write(&run.stdout, &stream(&entries));
    contract::assert_metadata(
        &Adapter,
        &run,
        &fake,
        metadata(json!({
            "sesion": CONVERSATION,
            "estado_resultado": "SUCCESS",
            "acciones_denegadas": actions,
            "error": format!("{error}; permiso denegado en modo headless: write_file")
        })),
    );
}

#[test]
fn metadata_falls_back_to_jetski_stderr_when_denied_actions_names_no_action() {
    let dir = tempfile::tempdir().unwrap();
    let run = contract::observed_run(dir.path(), "antigravity-cli");
    let fake = FakeIo::default();
    let denied = json!([{"display_name": "ReadFile"}]);
    let jetski = r#"jetski: no output produced — a tool required the "read_file" permission that headless mode cannot prompt for, so it was auto-denied."#;
    write(
        &run.stdout,
        &stream(&[json!({
            "event": "result",
            "result": {
                "conversation_id": CONVERSATION,
                "status": "SUCCESS",
                "response": "",
                "denied_actions": denied
            }
        })]),
    );
    write(
        &run.stderr,
        &format!("{jetski}\njetski: session finished\n"),
    );
    contract::assert_metadata(
        &Adapter,
        &run,
        &fake,
        metadata(json!({
            "sesion": CONVERSATION,
            "estado_resultado": "SUCCESS",
            "acciones_denegadas": denied,
            "error": jetski
        })),
    );
}

fn classify_stream(events: &[Value], state: WorkerExit) -> Option<WorkerOutcome> {
    let dir = tempfile::tempdir().unwrap();
    let run = contract::observed_run(dir.path(), "antigravity-cli");
    let fake = FakeIo::default();
    write(&run.stdout, &stream(events));
    let metadata = Adapter.metadata(&run, &fake.io()).unwrap();
    let report = Adapter.final_report(&run, &fake.io()).unwrap();
    Adapter.classify_result(
        &WorkerOutcome { state, cause: None },
        metadata.as_ref(),
        report.as_deref(),
    )
}

fn failed(cause: Option<&str>) -> Option<WorkerOutcome> {
    Some(WorkerOutcome {
        state: WorkerExit::Fallido,
        cause: cause.map(str::to_owned),
    })
}

#[test]
fn classification_turns_false_success_into_permission_and_quota_failures() {
    let denied = [
        json!({"event": "init", "conversation_id": "c1", "init": {"model": "gemini-4-neon"}}),
        json!({"event": "result", "result": {"conversation_id": "c1", "status": "SUCCESS", "response": "", "num_turns": 1,
            "denied_actions": [{"tool": "read_file", "target": "~/.claude/skills/always/SKILL.md"}]}}),
    ];
    assert_eq!(
        classify_stream(&denied, WorkerExit::Terminado),
        failed(Some("permisos"))
    );
    let reviewed = [
        json!({"event": "result", "result": {"status": "SUCCESS", "response": "Hallazgo real", "num_turns": 2,
        "denied_actions": [{"tool": "write_file"}]}}),
    ];
    assert_eq!(classify_stream(&reviewed, WorkerExit::Terminado), None);
    let quota = [
        json!({"event": "result", "result": {"status": "ERROR", "response": "",
        "error": "Individual quota reached for model claude-opus-5-5"}}),
    ];
    assert_eq!(
        classify_stream(&quota, WorkerExit::Terminado),
        failed(Some("cuota"))
    );
}

#[test]
fn stderr_agy_error_fills_a_missing_result_error() {
    let dir = tempfile::tempdir().unwrap();
    let run = contract::observed_run(dir.path(), "antigravity-cli");
    let fake = FakeIo::default();
    let short = "RESOURCE_EXHAUSTED (code 429): Individual quota reached. Resets in 1h1m3s.";
    write(
        &run.stdout,
        &stream(&[
            json!({"event": "result", "result": {"status": "ERROR", "response": "parcial"}}),
        ]),
    );
    write(
        &run.stderr,
        &format!(
            "AGY_ERROR: {}\nsalida\n",
            json!({"short_error": short, "status": "RESOURCE_EXHAUSTED", "error_code": 429, "retryable": true})
        ),
    );
    contract::assert_metadata(
        &Adapter,
        &run,
        &fake,
        metadata(json!({"estado_resultado": "ERROR", "error": short})),
    );
    let observed = Adapter.metadata(&run, &fake.io()).unwrap();
    contract::assert_classification(
        &Adapter,
        &WorkerOutcome {
            state: WorkerExit::Terminado,
            cause: None,
        },
        observed.as_ref(),
        Some("parcial"),
        failed(Some("cuota")),
    );
    write(&run.stderr, "AGY_ERROR: no es json\n");
    contract::assert_metadata(
        &Adapter,
        &run,
        &fake,
        metadata(json!({"estado_resultado": "ERROR", "error": "no es json"})),
    );
    write(
        &run.stdout,
        &stream(&[json!({"event": "result", "result": {"status": "ERROR", "error": "de stdout"}})]),
    );
    contract::assert_metadata(
        &Adapter,
        &run,
        &fake,
        metadata(json!({"estado_resultado": "ERROR", "error": "de stdout"})),
    );
}

#[test]
fn classification_follows_rule_order_and_respects_forced_exits() {
    let outcome = |state| WorkerOutcome { state, cause: None };
    let fields = |value: Value| SessionMetadata(value.as_object().unwrap().clone());
    let cases = [
        (
            json!({"error": "Rate-limit hit; required the 'write' permission"}),
            WorkerExit::Fallido,
            None,
            failed(Some("cuota")),
        ),
        (
            json!({"error": "QUOTA for today was EXCEEDED"}),
            WorkerExit::Terminado,
            None,
            failed(Some("cuota")),
        ),
        (
            json!({"error": "tool required the \"shell\" permission"}),
            WorkerExit::Terminado,
            Some("informe"),
            failed(Some("permisos")),
        ),
        (
            json!({"error": {"message": "permission denied"}}),
            WorkerExit::Terminado,
            None,
            failed(Some("permisos")),
        ),
        (
            json!({"acciones_denegadas": [1], "estado_resultado": "ERROR"}),
            WorkerExit::Fallido,
            Some(""),
            failed(Some("permisos")),
        ),
        (
            json!({"error": "otro", "estado_resultado": "ERROR"}),
            WorkerExit::Terminado,
            Some("informe"),
            failed(None),
        ),
        (
            json!({"estado_resultado": "ERROR"}),
            WorkerExit::Fallido,
            None,
            None,
        ),
        (
            json!({"error": "", "acciones_denegadas": []}),
            WorkerExit::Terminado,
            None,
            None,
        ),
        (json!({}), WorkerExit::Terminado, None, None),
    ];
    for (metadata, state, report, expected) in cases {
        contract::assert_classification(
            &Adapter,
            &outcome(state),
            Some(&fields(metadata)),
            report,
            expected,
        );
    }
    contract::assert_classification(&Adapter, &outcome(WorkerExit::Terminado), None, None, None);
    let quota = fields(json!({"error": "individual quota reached", "estado_resultado": "ERROR"}));
    for state in [WorkerExit::Timeout, WorkerExit::Cancelado] {
        contract::assert_classification(&Adapter, &outcome(state), Some(&quota), None, None);
    }
}

#[test]
fn transcript_sources_are_the_owned_stdout_only() {
    let dir = tempfile::tempdir().unwrap();
    let run = ObservedRun {
        session_id: Some(CONVERSATION.into()),
        ..contract::observed_run(dir.path(), "antigravity-cli")
    };
    write(&run.stdout, STDOUT);
    contract::assert_transcript_sources(
        &Adapter,
        &run,
        &FakeIo::default().home(dir.path()),
        &[TranscriptSource {
            identity: "stdout".into(),
            priority: 0,
            location: TranscriptLocation::OwnedLog(run.stdout.clone()),
        }],
    );
}

fn event(id: &str, kind: &str, content: Value) -> Value {
    json!({"id": id, "agentId": launch(), "parentAgentId": "root", "role": "implementation", "provider": "antigravity", "model": "modelo-1", "effort": "high", "timestampSource": "received", "kind": kind, "content": content})
}

#[test]
fn normalize_stdout_tools_provisional_text_and_turn_result() {
    let call = format!("{CONVERSATION}:1");
    let step = format!("step:{CONVERSATION}:2");
    contract::assert_normalized(
        &Adapter,
        &contract::records("stdout", STDOUT),
        &[
            event(
                "stdout:0",
                "status",
                json!({"state": "running", "detail": null}),
            ),
            event(
                &format!("tool:{call}"),
                "tool_use",
                json!({"callId": call, "name": "run_command", "inputSummary": "echo hola", "console": null}),
            ),
            event(
                &format!("tool:{call}:result"),
                "tool_result",
                json!({"callId": call, "output": "hola\r\n", "isError": false}),
            ),
            event(
                &step,
                "message",
                json!({"speaker": "assistant", "text": "Hola", "provisional": true}),
            ),
            event(
                &step,
                "message",
                json!({"speaker": "assistant", "text": "Hola, listo.", "provisional": false}),
            ),
            event(
                "stdout:1295",
                "result",
                json!({"scope": "turn", "outcome": "succeeded", "summary": "Hola, listo.", "exitCode": null}),
            ),
        ],
    );
}

#[test]
fn normalize_keys_updates_by_record_and_bounds_tool_and_text_content() {
    let records = contract::records("stdout", STDOUT);
    let mut context = contract::transcript_context("antigravity");
    let keys: Vec<_> = records
        .iter()
        .flat_map(|record| Adapter.normalize(record, &mut context).unwrap())
        .map(|observed| observed.dedup_key)
        .collect();
    let call = format!("tool:{CONVERSATION}:1");
    assert_eq!(
        keys,
        [
            "stdout:0".to_owned(),
            call.clone(),
            format!("{call}:result"),
            "stdout:807".into(),
            "stdout:985".into(),
            "stdout:1295".into()
        ]
    );
    assert!(context.correlation.is_empty());

    let secret = format!("sk-{}", "C".repeat(24));
    let update = |index: u64, state: &str, extra: Value| {
        let mut step = json!({"conversation_id": "c", "step_index": index, "state": state});
        step.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        json!({"event": "step_update", "step_update": step})
    };
    let lines = [
        update(
            0,
            "ACTIVE",
            json!({"step_type": "agent_response", "text_delta": "Clave: "}),
        ),
        update(
            0,
            "ACTIVE",
            json!({"step_type": "agent_response", "text_delta": &secret[..12]}),
        ),
        update(
            0,
            "DONE",
            json!({"step_type": "agent_response", "text_delta": &secret[12..]}),
        ),
        update(
            1,
            "ACTIVE",
            json!({"step_type": "tool", "tool_name": "write_file", "tool_info": {"name": "write_file", "parameters": {"path": "a.rs", "content": "x"}}}),
        ),
        update(
            1,
            "DONE",
            json!({"step_type": "tool", "tool_info": {"parameters": {"path": "a.rs"}, "error": {"type": "denied", "message": "acción denegada"}}}),
        ),
        update(
            2,
            "DONE",
            json!({"step_type": "tool", "tool_info": {"name": "run_command", "output": {"code": 1}, "error": {"type": "x"}}}),
        ),
        update(3, "DONE", json!({"step_type": "user_input"})),
        update(
            4,
            "ACTIVE",
            json!({"step_type": "agent_response", "text_delta": "x".repeat(TEXT_LIMIT + 10)}),
        ),
        json!({"event": "step_update", "step_update": {"step_index": "1", "text_delta": "sin índice"}}),
        json!({"event": "result", "result": {"status": "ERROR", "response": ""}}),
        json!({"event": "result", "result": {"status": "INTERRUPTED"}}),
        json!({"event": "result", "result": {"status": "WAITING"}}),
        json!({"event": "result", "result": {"status": "RUNNING"}}),
        json!({"event": "result", "result": {"status": "DESCONOCIDO"}}),
        json!({"event": "result", "result": {}}),
    ];
    let records: Vec<_> = lines
        .iter()
        .enumerate()
        .map(|(offset, line)| contract::record("mezcla", offset as u64, &line.to_string()))
        .collect();
    let turn = |id: &str, outcome: &str| json!({"id": id, "kind": "result", "content": {"scope": "turn", "outcome": outcome, "summary": null, "exitCode": null}});
    contract::assert_normalized(
        &Adapter,
        &records,
        &[
            json!({"id": "step:c:0", "content": {"speaker": "assistant", "text": "Clave: ", "provisional": true}}),
            json!({"id": "step:c:0", "content": {"speaker": "assistant", "text": format!("Clave: {}", &secret[..12]), "provisional": true}}),
            json!({"id": "step:c:0", "content": {"speaker": "assistant", "text": "Clave: [redactado]", "provisional": false}}),
            json!({"id": "tool:c:1", "content": {"callId": "c:1", "name": "write_file", "inputSummary": "{\"path\":\"a.rs\",\"content\":\"x\"}", "console": null}}),
            json!({"id": "tool:c:1", "content": {"callId": "c:1", "name": "", "inputSummary": "a.rs", "console": null}}),
            json!({"id": "tool:c:1:result", "content": {"callId": "c:1", "output": "acción denegada", "isError": true}}),
            json!({"id": "tool:c:2", "content": {"callId": "c:2", "name": "run_command", "inputSummary": "", "console": null}}),
            json!({"id": "tool:c:2:result", "content": {"callId": "c:2", "output": "{\"type\":\"x\"}", "isError": true}}),
            json!({"id": "step:c:4", "kind": "message"}),
            turn("mezcla:9", "failed"),
            turn("mezcla:10", "canceled"),
            json!({"id": "mezcla:11", "kind": "status", "content": {"state": "awaiting_input", "detail": null}}),
            json!({"id": "mezcla:12", "kind": "status", "content": {"state": "running", "detail": null}}),
        ],
    );
}

#[test]
fn provisional_step_text_keeps_only_the_delta_prefix_that_fits() {
    let limit = 2 * TEXT_LIMIT;
    let delta = |text: String| {
        let line = json!({"event": "step_update", "step_update": {"conversation_id": "c", "step_index": 0, "state": "ACTIVE", "step_type": "agent_response", "text_delta": text}});
        contract::record("stdout", 0, &line.to_string())
    };
    let mut context = contract::transcript_context("antigravity");
    for text in ["a".repeat(limit - 3), "é".repeat(4 * TEXT_LIMIT)] {
        Adapter.normalize(&delta(text), &mut context).unwrap();
    }
    let stored = &context.correlation["step:c:0"];
    assert_eq!(*stored, format!("{}é", "a".repeat(limit - 3)));
    assert!(stored.capacity() <= 2 * limit, "{}", stored.capacity());
}
