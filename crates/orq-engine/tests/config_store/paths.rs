use std::ffi::OsString;
use std::fs::{self, File};
use std::path::{Path, PathBuf};

use orq_engine::store::paths::{DataFiles, DataRoot, Overrides, PathEnv, PathError};
use tempfile::TempDir;

fn env(local: &Path, data_dir: Option<&Path>) -> PathEnv {
    PathEnv {
        data_dir: data_dir.map(OsString::from),
        legacy_history: None,
        local_data: Some(local.to_path_buf()),
    }
}

fn overlap(local: &Path, root: PathBuf) -> bool {
    matches!(
        DataRoot::resolve(&env(local, Some(&root))),
        Err(PathError::LegacyOverlap { .. })
    )
}

#[test]
fn data_root_defaults_to_local_app_folder_and_names_contract_paths() {
    let local = TempDir::new().unwrap();
    let root = DataRoot::resolve(&env(local.path(), None)).unwrap();
    let base = local.path().join("OrquestadorDesktop");
    assert_eq!(root.path(), base);
    assert_eq!(root.providers(), base.join("proveedores.json"));
    assert_eq!(root.policy(), base.join("politica.json"));
    assert_eq!(root.history(), base.join("historico.sqlite3"));
    assert_eq!(root.app_db(), base.join("app.sqlite3"));
    assert_eq!(root.capacity(), base.join("capacity.json"));
    assert_eq!(root.resources(), base.join("resources"));
    assert_eq!(root.backups(), base.join("backups"));
    assert_eq!(root.data_lock(), base.join("data.lock"));
    assert_eq!(root.server_lock(), base.join("server.lock"));
    let run = uuid::Uuid::nil();
    assert_eq!(root.run_dir(run), base.join("runs").join(run.to_string()));
    assert!(!base.exists());
}

#[test]
fn absolute_data_dir_env_wins_and_empty_value_is_ignored() {
    let local = TempDir::new().unwrap();
    let custom = local.path().join("datos");
    let root = DataRoot::resolve(&env(local.path(), Some(&custom))).unwrap();
    assert_eq!(root.path(), custom);
    let empty = PathEnv {
        data_dir: Some(OsString::new()),
        ..env(local.path(), None)
    };
    assert_eq!(
        DataRoot::resolve(&empty).unwrap().path(),
        local.path().join("OrquestadorDesktop")
    );
}

#[test]
fn relative_data_dir_and_missing_local_folder_are_rejected() {
    let local = TempDir::new().unwrap();
    let relative = DataRoot::resolve(&env(local.path(), Some(Path::new("datos"))));
    assert!(matches!(relative, Err(PathError::RelativeDataDir(_))));
    let missing = DataRoot::resolve(&PathEnv::default());
    assert!(matches!(missing, Err(PathError::MissingLocalData)));
}

#[test]
fn legacy_folder_and_its_aliases_are_rejected_as_data_root() {
    let local = TempDir::new().unwrap();
    let base = local.path();
    fs::create_dir(base.join("orquestador")).unwrap();
    assert!(overlap(base, base.join("orquestador")));
    assert!(overlap(base, base.join("ORQUESTADOR").join("sub")));
    assert!(overlap(base, base.join("x").join("..").join("orquestador")));
    assert!(overlap(base, base.to_path_buf()));
    assert!(!overlap(base, base.join("orquestador-desktop")));
    assert!(!overlap(base, base.join("OrquestadorDesktop")));
    let message = DataRoot::resolve(&env(base, Some(&base.join("orquestador"))))
        .unwrap_err()
        .to_string();
    assert!(message.contains("se solapa con la carpeta del orquestador anterior"));
}

#[cfg(windows)]
#[test]
fn junction_into_legacy_folder_is_rejected() {
    let local = TempDir::new().unwrap();
    let base = local.path();
    fs::create_dir(base.join("orquestador")).unwrap();
    let link = base.join("enlace");
    let status = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(&link)
        .arg(base.join("orquestador"))
        .output()
        .unwrap()
        .status;
    assert!(status.success());
    assert!(overlap(base, link.join("datos")));
}

#[test]
fn explicit_overrides_take_precedence_per_file() {
    let local = TempDir::new().unwrap();
    let root = DataRoot::resolve(&env(local.path(), None)).unwrap();
    let config = local.path().join("otra").join("p.json");
    let db = local.path().join("h.sqlite3");
    let files = root.files(&Overrides {
        config: Some(&config),
        policy: None,
        db: Some(&db),
    });
    assert_eq!(
        files,
        DataFiles {
            providers: config,
            policy: root.policy(),
            history: db,
        }
    );
    assert_eq!(
        root.files(&Overrides::default()),
        DataFiles {
            providers: root.providers(),
            policy: root.policy(),
            history: root.history(),
        }
    );
}

#[test]
fn legacy_history_source_follows_migration_precedence() {
    let local = TempDir::new().unwrap();
    let explicit = local.path().join("explicito.sqlite3");
    let from_env = local.path().join("entorno.sqlite3");
    let mut env = env(local.path(), None);
    let fallback = local.path().join("orquestador").join("historico.sqlite3");
    assert_eq!(env.legacy_history_source(None), Some(fallback.clone()));
    env.legacy_history = Some(OsString::new());
    assert_eq!(env.legacy_history_source(None), Some(fallback));
    env.legacy_history = Some(from_env.clone().into());
    assert_eq!(env.legacy_history_source(None), Some(from_env));
    assert_eq!(env.legacy_history_source(Some(&explicit)), Some(explicit));
}

#[test]
fn root_locks_coordinate_shared_and_exclusive_access() {
    let local = TempDir::new().unwrap();
    let root = DataRoot::resolve(&env(local.path(), None)).unwrap();
    let probe = || File::open(root.data_lock()).unwrap();
    let exclusive = root.lock_exclusive().unwrap();
    assert!(probe().try_lock_shared().is_err());
    drop(exclusive);
    let shared = root.lock_shared().unwrap();
    assert!(probe().try_lock_shared().is_ok());
    assert!(probe().try_lock().is_err());
    drop(shared);
    assert!(probe().try_lock().is_ok());
}

#[cfg(windows)]
#[test]
fn legacy_history_aliases_are_protected() {
    let local = TempDir::new().unwrap();
    let base = local.path();
    let legacy_dir = base.join("orquestador");
    fs::create_dir(&legacy_dir).unwrap();
    let history = legacy_dir.join("historico.sqlite3");
    File::create(&history).unwrap();
    let custom = base.join("propio").join("entorno.sqlite3");
    fs::create_dir(custom.parent().unwrap()).unwrap();
    let link = base.join("enlace");
    let status = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(&link)
        .arg(&legacy_dir)
        .output()
        .unwrap()
        .status;
    assert!(status.success());
    let env = PathEnv {
        legacy_history: Some(custom.clone().into()),
        ..env(base, None)
    };
    let verbatim = |path: &Path| PathBuf::from(format!(r"\\?\{}", path.display()));
    for alias in [
        history.clone(),
        PathBuf::from(history.display().to_string().to_uppercase()),
        verbatim(&history),
        base.join("x")
            .join("..")
            .join("orquestador")
            .join("otro.sqlite3"),
        link.join("historico.sqlite3"),
        custom.clone(),
        verbatim(&PathBuf::from(custom.display().to_string().to_uppercase())),
    ] {
        assert!(env.protects_history(&alias), "{}", alias.display());
    }
    for other in [
        base.join("propio").join("otro.sqlite3"),
        base.join("orquestador-desktop").join("historico.sqlite3"),
    ] {
        assert!(!env.protects_history(&other), "{}", other.display());
    }
}
