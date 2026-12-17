use std::fs;
use std::path::Path;
use std::thread;

use orq_core::config::load;
use orq_engine::providers::REGISTRY;
use orq_engine::store::config::{
    ConfigStoreError, DEFAULT_POLICY, DEFAULT_PROVIDERS, install_defaults, read,
    set_provider_enabled, write_atomic,
};
use orq_engine::store::paths::{DataFiles, DataRoot, Overrides, PathEnv};
use serde_json::{Value, json};
use tempfile::TempDir;

struct Store {
    dir: TempDir,
    root: DataRoot,
    files: DataFiles,
}

impl Store {
    fn new(providers: &str) -> Self {
        let dir = TempDir::new().unwrap();
        let root = DataRoot::resolve(&PathEnv {
            data_dir: Some(dir.path().join("datos").into()),
            local_data: Some(dir.path().to_path_buf()),
        })
        .unwrap();
        let files = root.files(&Overrides::default());
        fs::create_dir_all(root.path()).unwrap();
        fs::write(&files.providers, providers).unwrap();
        fs::write(&files.policy, DEFAULT_POLICY).unwrap();
        Self { dir, root, files }
    }

    fn toggle(&self, provider: &str, enabled: bool) -> Result<Value, ConfigStoreError> {
        let revision = read(&self.files)?.revision;
        let lock = self.root.lock_exclusive().unwrap();
        let outcome = set_provider_enabled(
            &lock,
            &self.files,
            &revision,
            provider,
            enabled,
            &REGISTRY.validation(),
        )?;
        assert_eq!(outcome.revision, read(&self.files).unwrap().revision);
        Ok(serde_json::to_value(outcome).unwrap())
    }

    fn providers(&self) -> String {
        fs::read_to_string(&self.files.providers).unwrap()
    }
}

fn parsed(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

fn with_provider(id: &str, change: impl FnOnce(&mut Value)) -> String {
    let mut providers = parsed(DEFAULT_PROVIDERS);
    let provider = providers["proveedores"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|provider| provider["id"] == id)
        .unwrap();
    change(provider);
    serde_json::to_string_pretty(&providers).unwrap()
}

fn entries(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn defaults_pass_configuration_validation() {
    load(DEFAULT_PROVIDERS, DEFAULT_POLICY, &REGISTRY.validation()).unwrap();
    assert!(!DEFAULT_PROVIDERS.contains("petición del usuario"));
    assert!(!DEFAULT_PROVIDERS.contains("\"simulado\""));
}

#[test]
fn revision_is_a_strong_etag_over_both_documents() {
    let store = Store::new(DEFAULT_PROVIDERS);
    let first = read(&store.files).unwrap();
    assert_eq!(first, read(&store.files).unwrap());
    let etag = first.revision.etag();
    assert_eq!(etag.len(), 66);
    assert!(etag.starts_with('"') && etag.ends_with('"'));
    assert!(
        etag[1..65]
            .chars()
            .all(|character| character.is_ascii_hexdigit())
    );
    fs::write(&store.files.policy, format!("{DEFAULT_POLICY} ")).unwrap();
    let policy_changed = read(&store.files).unwrap().revision;
    assert_ne!(policy_changed, first.revision);
    fs::write(&store.files.policy, DEFAULT_POLICY).unwrap();
    fs::write(&store.files.providers, format!("{DEFAULT_PROVIDERS} ")).unwrap();
    assert_ne!(read(&store.files).unwrap().revision, first.revision);
    assert_ne!(read(&store.files).unwrap().revision, policy_changed);
}

#[test]
fn revision_bytes_are_the_lowercase_padded_sha256_of_both_documents() {
    let store = Store::new("{}");
    fs::write(&store.files.policy, "[]").unwrap();
    assert_eq!(
        read(&store.files).unwrap().revision.etag(),
        "\"48e495deeb74e24c056811e3b9c1b18cddd3d837eb1666706dd6efc663f898bd\""
    );
}

#[test]
fn missing_document_is_an_io_error() {
    let store = Store::new(DEFAULT_PROVIDERS);
    fs::remove_file(&store.files.policy).unwrap();
    assert!(matches!(
        read(&store.files),
        Err(ConfigStoreError::Io { .. })
    ));
}

#[test]
fn toggle_changes_only_the_enabled_flag_and_keeps_layout() {
    let original = DEFAULT_PROVIDERS.replace('\n', "\r\n");
    let store = Store::new(&original);
    let outcome = store.toggle("codex", false).unwrap();
    assert_eq!(
        outcome,
        json!({"proveedor": "codex", "habilitado": false, "estado_verificacion": "verificado"})
    );
    let written = store.providers();
    assert!(written.ends_with("}\r\n"));
    assert!(!written.replace("\r\n", "").contains('\n'));
    let mut expected = parsed(&original);
    expected["proveedores"][1]["habilitado"] = json!(false);
    let written = parsed(&written);
    assert_eq!(written, expected);
    assert_eq!(
        serde_json::to_string(&written).unwrap(),
        serde_json::to_string(&expected).unwrap()
    );
    assert_eq!(
        entries(store.root.path()),
        ["data.lock", "politica.json", "proveedores.json"]
    );
    assert_eq!(store.toggle("codex", true).unwrap()["habilitado"], true);
}

#[test]
fn unchanged_toggle_keeps_file_and_revision() {
    let store = Store::new(DEFAULT_PROVIDERS);
    let before = read(&store.files).unwrap();
    store.toggle("claude", true).unwrap();
    assert_eq!(read(&store.files).unwrap(), before);
}

#[test]
fn stale_revision_is_a_conflict_and_leaves_the_file() {
    let store = Store::new(DEFAULT_PROVIDERS);
    let stale = read(&store.files).unwrap().revision;
    let edited = with_provider("kimi", |provider| provider["concurrencia_max"] = json!(2));
    fs::write(&store.files.providers, &edited).unwrap();
    let lock = store.root.lock_exclusive().unwrap();
    let result = set_provider_enabled(
        &lock,
        &store.files,
        &stale,
        "kimi",
        false,
        &REGISTRY.validation(),
    );
    assert!(matches!(result, Err(ConfigStoreError::Conflict)));
    assert_eq!(
        result.unwrap_err().to_string(),
        "La configuración ha cambiado."
    );
    assert_eq!(store.providers(), edited);
}

#[test]
fn concurrent_toggles_with_one_revision_let_a_single_writer_win() {
    let store = Store::new(DEFAULT_PROVIDERS);
    let revision = read(&store.files).unwrap().revision;
    let results: Vec<_> = thread::scope(|scope| {
        let writers: Vec<_> = ["codex", "kimi", "antigravity"]
            .into_iter()
            .map(|provider| {
                let (store, revision) = (&store, &revision);
                scope.spawn(move || {
                    let lock = store.root.lock_exclusive().unwrap();
                    set_provider_enabled(
                        &lock,
                        &store.files,
                        revision,
                        provider,
                        false,
                        &REGISTRY.validation(),
                    )
                })
            })
            .collect();
        writers
            .into_iter()
            .map(|writer| writer.join().unwrap())
            .collect()
    });
    let winners = results.iter().filter(|result| result.is_ok()).count();
    let conflicts = results
        .iter()
        .filter(|result| matches!(result, Err(ConfigStoreError::Conflict)))
        .count();
    assert_eq!((winners, conflicts), (1, 2));
    let disabled = parsed(&store.providers())["proveedores"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|provider| provider["habilitado"] == false)
        .count();
    assert_eq!(disabled, 1);
}

#[test]
fn unknown_provider_is_reported_plainly() {
    let store = Store::new(DEFAULT_PROVIDERS);
    let error = store.toggle("nope", false).unwrap_err();
    assert!(matches!(error, ConfigStoreError::UnknownProvider(_)));
    assert_eq!(error.to_string(), "proveedor desconocido: nope");
}

#[test]
fn enabling_an_unverified_provider_is_refused_before_writing() {
    let providers = with_provider("kimi", |provider| {
        provider["estado_verificacion"] = json!("parcial");
        provider["habilitado"] = json!(false);
    });
    let store = Store::new(&providers);
    let error = store.toggle("kimi", true).unwrap_err();
    assert!(matches!(error, ConfigStoreError::Unverified(_)));
    assert_eq!(
        error.to_string(),
        "proveedores[kimi]: no se puede habilitar un proveedor con estado_verificacion 'parcial'"
    );
    assert_eq!(store.providers(), providers);
    assert_eq!(
        store.toggle("kimi", false).unwrap()["estado_verificacion"],
        "parcial"
    );
}

#[test]
fn invalid_candidate_configuration_is_not_written() {
    let providers = with_provider("codex", |provider| provider["concurencia_max"] = json!(2));
    let store = Store::new(&providers);
    let error = store.toggle("codex", false).unwrap_err();
    assert!(matches!(error, ConfigStoreError::Invalid(_)));
    assert!(
        error
            .to_string()
            .starts_with("Configuración no válida:\n  - ")
    );
    assert_eq!(store.providers(), providers);
}

#[test]
fn defaults_initialize_only_an_empty_data_root() {
    let store = Store::new(DEFAULT_PROVIDERS);
    fs::remove_file(&store.files.providers).unwrap();
    fs::remove_file(&store.files.policy).unwrap();
    assert!(install_defaults(&store.files).unwrap());
    assert_eq!(store.providers(), DEFAULT_PROVIDERS);
    assert_eq!(
        fs::read_to_string(&store.files.policy).unwrap(),
        DEFAULT_POLICY
    );
    fs::write(&store.files.providers, "{}").unwrap();
    assert!(!install_defaults(&store.files).unwrap());
    assert_eq!(store.providers(), "{}");
    fs::remove_file(&store.files.providers).unwrap();
    assert!(!install_defaults(&store.files).unwrap());
    assert!(!store.files.providers.exists());
    assert!(store.dir.path().join("datos").is_dir());
}

#[test]
fn an_interrupted_default_install_is_completed_without_overwriting() {
    let store = Store::new("{}");
    fs::remove_file(&store.files.policy).unwrap();
    let intent = store.root.path().join("defaults.pending");
    fs::write(&intent, "").unwrap();

    assert!(install_defaults(&store.files).unwrap());

    assert_eq!(store.providers(), "{}");
    assert_eq!(
        fs::read_to_string(&store.files.policy).unwrap(),
        DEFAULT_POLICY
    );
    assert!(!intent.exists());
    assert!(!install_defaults(&store.files).unwrap());
}

#[test]
fn atomic_writes_reach_paths_beyond_the_windows_path_limit() {
    let dir = TempDir::new().unwrap();
    let deep = (0..30).fold(dir.path().to_path_buf(), |path, index| {
        path.join(format!("carpeta{index:02}"))
    });
    let file = deep.join("registro.json");
    assert!(file.as_os_str().len() > 260);

    write_atomic(&file, b"{}").unwrap();
    write_atomic(&file, b"[]").unwrap();

    assert_eq!(fs::read(&file).unwrap(), b"[]");
}

#[test]
fn toggling_preserves_utf8_notes_and_explicit_claude_tier() {
    let original = with_provider("antigravity", |provider| {
        provider["_nota_utf8"] = json!("mínimas y catálogo");
    });
    let store = Store::new(&original);
    for enabled in [false, true] {
        store.toggle("antigravity", enabled).unwrap();
        let bytes = fs::read(&store.files.providers).unwrap();
        let note = "mínimas y catálogo".as_bytes();
        assert!(bytes.windows(note.len()).any(|window| window == note));
        assert!(!bytes.windows(4).any(|window| window == br"\u00"));
        let (config, _) = load(&store.providers(), DEFAULT_POLICY, &REGISTRY.validation()).unwrap();
        let model = orq_core::config::find_model(&config, "antigravity", "gemini-4-neon").unwrap();
        assert_eq!(model.claude_tier, Some(orq_core::config::ClaudeTier::Opus));
    }
}

#[test]
fn disabled_automatic_quota_never_calls_the_provider_runner() {
    use std::sync::Arc;

    use orq_engine::commands::CommandError;
    use orq_engine::commands::context::CommandContext;
    use orq_engine::commands::quota::{QuotaRequest, quota};
    use orq_engine::providers::{
        AdapterError, CommandOutput, CommandRequest, CommandRunner, ProcessSession, ProviderIo,
        SessionRequest,
    };

    struct UnexpectedCommand;

    impl CommandRunner for UnexpectedCommand {
        fn run(&self, _: &CommandRequest) -> Result<CommandOutput, AdapterError> {
            panic!("disabled provider ran a command")
        }

        fn spawn(&self, _: &SessionRequest) -> Result<Box<dyn ProcessSession>, AdapterError> {
            panic!("disabled provider spawned a process")
        }
    }

    let providers = with_provider("codex", |provider| provider["habilitado"] = false.into());
    let store = Store::new(&providers);
    let context = CommandContext::load(&store.root, Overrides::default(), &REGISTRY).unwrap();
    let io = ProviderIo::system(Arc::new(UnexpectedCommand));
    let request = QuotaRequest {
        provider: Some("codex"),
        budget: None,
        remaining: None,
        source: None,
        time: None,
        capacity: None,
    };
    assert!(
        matches!(quota(&context, &io, request), Err(CommandError::Rejected(message))
        if message == "codex está deshabilitado en proveedores.json: no se consulta su cuota")
    );
}

#[test]
fn explicit_files_of_the_active_root_take_the_data_lock() {
    use std::fs::File;

    use orq_engine::commands::context::CommandContext;

    let store = Store::new(DEFAULT_PROVIDERS);
    let probe = || File::open(store.root.data_lock()).unwrap();
    let aliased = |name: &str| store.root.path().join(".").join(name);
    let (providers, policy, history) = (
        aliased("proveedores.json"),
        aliased("politica.json"),
        aliased("historico.sqlite3"),
    );
    let rooted = Overrides {
        config: Some(&providers),
        policy: Some(&policy),
        db: Some(&history),
    };
    let context = CommandContext::load(&store.root, rooted, &REGISTRY).unwrap();
    assert!(probe().try_lock().is_err());
    drop(context);
    assert!(probe().try_lock().is_ok());

    let external = store.dir.path().join("externo");
    fs::create_dir(&external).unwrap();
    for (source, name) in [
        (&store.files.providers, "proveedores.json"),
        (&store.files.policy, "politica.json"),
    ] {
        fs::copy(source, external.join(name)).unwrap();
    }
    let (providers, policy, history) = (
        external.join("proveedores.json"),
        external.join("politica.json"),
        external.join("historico.sqlite3"),
    );
    let independent = Overrides {
        config: Some(&providers),
        policy: Some(&policy),
        db: Some(&history),
    };
    let context = CommandContext::load(&store.root, independent, &REGISTRY).unwrap();
    assert!(probe().try_lock().is_ok());
    drop(context);
}

#[test]
fn toggling_a_document_whose_root_is_not_an_object_is_a_configuration_error() {
    let store = Store::new("[]");
    match store.toggle("codex", true) {
        Err(ConfigStoreError::Invalid(error)) => {
            assert_eq!(error.errors[0], "raíz: debe ser un objeto");
        }
        other => panic!("se esperaba un error de configuración: {other:?}"),
    }
    assert_eq!(store.providers(), "[]");
}

#[test]
fn concurrent_quota_readings_keep_every_cached_budget() {
    use std::sync::{Arc, Barrier};

    use orq_engine::commands::context::CommandContext;
    use orq_engine::commands::quota::{QuotaRequest, quota};
    use orq_engine::providers::{
        AdapterError, CommandOutput, CommandRequest, CommandRunner, ProcessSession, ProviderIo,
        SessionRequest,
    };

    struct NoCommands;

    impl CommandRunner for NoCommands {
        fn run(&self, _: &CommandRequest) -> Result<CommandOutput, AdapterError> {
            panic!("a manual reading ran a command")
        }

        fn spawn(&self, _: &SessionRequest) -> Result<Box<dyn ProcessSession>, AdapterError> {
            panic!("a manual reading spawned a process")
        }
    }

    let store = Store::new(DEFAULT_PROVIDERS);
    let budgets = ["claude-suscripcion", "codex-suscripcion"];
    for round in 0..40 {
        let _ = fs::remove_file(store.root.capacity());
        let start = Barrier::new(budgets.len());
        thread::scope(|scope| {
            for budget in budgets {
                let (store, start) = (&store, &start);
                scope.spawn(move || {
                    let context =
                        CommandContext::load(&store.root, Overrides::default(), &REGISTRY).unwrap();
                    let io = ProviderIo::system(Arc::new(NoCommands));
                    let request = QuotaRequest {
                        provider: None,
                        budget: Some(budget),
                        remaining: Some(f64::from(round)),
                        source: None,
                        time: None,
                        capacity: None,
                    };
                    start.wait();
                    quota(&context, &io, request).unwrap();
                });
            }
        });
        let cache: Value = parsed(&fs::read_to_string(store.root.capacity()).unwrap());
        for budget in budgets {
            assert_eq!(
                cache["presupuestos"][budget]["restante_pct"],
                f64::from(round),
                "{round}: {cache}"
            );
        }
    }
}

mod unanswered {
    use std::time::Duration;

    use orq_engine::providers::{
        AdapterError, CommandOutput, CommandRequest, CommandRunner, ProcessSession, SessionRequest,
    };

    pub struct Unanswered;

    struct Session {
        initialized: bool,
    }

    fn timeout(after: Duration) -> AdapterError {
        AdapterError::Timeout(format!("sin respuesta en {} s", after.as_secs()))
    }

    impl ProcessSession for Session {
        fn write(&mut self, _: &[u8]) -> Result<(), AdapterError> {
            Ok(())
        }

        fn read_line(&mut self, after: Duration) -> Result<Option<String>, AdapterError> {
            if self.initialized {
                return Err(timeout(after));
            }
            self.initialized = true;
            Ok(Some(r#"{"id":1,"result":{}}"#.into()))
        }

        fn close(&mut self, _: Duration) {}
    }

    impl CommandRunner for Unanswered {
        fn run(&self, request: &CommandRequest) -> Result<CommandOutput, AdapterError> {
            Err(timeout(request.timeout))
        }

        fn spawn(&self, _: &SessionRequest) -> Result<Box<dyn ProcessSession>, AdapterError> {
            Ok(Box::new(Session { initialized: false }))
        }
    }
}

#[test]
fn automatic_quota_without_answer_keeps_every_budget_unknown() {
    use std::sync::Arc;

    use orq_engine::commands::context::CommandContext;
    use orq_engine::commands::quota::{QuotaRequest, quota};
    use orq_engine::providers::ProviderIo;

    let store = Store::new(DEFAULT_PROVIDERS);
    let context = CommandContext::load(&store.root, Overrides::default(), &REGISTRY).unwrap();
    let io = ProviderIo::system(Arc::new(unanswered::Unanswered));
    for (provider, budgets, warning) in [
        (
            "claude",
            &[("claude-suscripcion", "scope null")][..],
            "/usage: sin respuesta en 60 s; tratar la cuota como desconocida, no como libre",
        ),
        (
            "codex",
            &[("codex-suscripcion", "limit_id codex")],
            "app-server sin respuesta a account/rateLimits/read: cuota desconocida, no libre",
        ),
        (
            "antigravity",
            &[
                ("antigravity-gemini", "limit_id gemini-models"),
                ("antigravity-argon", "limit_id gemini-4-argon"),
                ("antigravity-3p", "limit_id claude-and-gpt-models"),
            ],
            "agy -p /usage: sin respuesta en 60 s; tratar la cuota como desconocida, no como libre",
        ),
    ] {
        let request = QuotaRequest {
            provider: Some(provider),
            budget: None,
            remaining: None,
            source: None,
            time: None,
            capacity: None,
        };
        let reading = quota(&context, &io, request).unwrap();
        assert_eq!(reading["lectura"]["medidores"], json!([]), "{provider}");
        assert_eq!(reading["lectura"]["avisos"], json!([warning]), "{provider}");
        let unmatched = budgets.iter().map(|(budget, matcher)| {
            format!(
                "{provider}: el presupuesto {budget} no coincide con ningún medidor de esta lectura ({matcher}): restante desconocido; el grupo puede no existir en el plan de la cuenta o el modelo puede haber cambiado de id"
            )
        });
        let expected: Vec<String> = std::iter::once(warning.to_owned())
            .chain(unmatched)
            .collect();
        assert_eq!(reading["avisos"], json!(expected), "{provider}");
        for (budget, _) in budgets {
            let observation = &reading["presupuestos"][budget];
            assert_eq!(observation["restante_pct"], Value::Null, "{budget}");
            assert_eq!(observation["ventanas"], json!([]), "{budget}");
        }
    }
}

#[test]
fn catalog_without_answer_is_an_adapter_error() {
    use std::sync::Arc;

    use orq_engine::commands::CommandError;
    use orq_engine::commands::context::CommandContext;
    use orq_engine::commands::models::catalog;
    use orq_engine::providers::{AdapterError, ProviderIo};

    let store = Store::new(DEFAULT_PROVIDERS);
    let context = CommandContext::load(&store.root, Overrides::default(), &REGISTRY).unwrap();
    let io = ProviderIo::system(Arc::new(unanswered::Unanswered));
    assert!(matches!(
        catalog(&context, &io, "codex"),
        Err(CommandError::Adapter(AdapterError::Timeout(message)))
            if message == "app-server sin respuesta a model/list"
    ));
}
