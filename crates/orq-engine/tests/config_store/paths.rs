use std::ffi::OsString;
use std::fs::File;
use std::path::Path;

use orq_engine::store::paths::{DataFiles, DataRoot, Overrides, PathEnv, PathError};
use tempfile::TempDir;

fn env(local: &Path, data_dir: Option<&Path>) -> PathEnv {
    PathEnv {
        data_dir: data_dir.map(OsString::from),
        local_data: Some(local.to_path_buf()),
    }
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
    assert_eq!(root.capacity(), base.join("capacity.json"));
    assert_eq!(root.resources(), base.join("resources"));
    assert_eq!(root.backups(), base.join("backups"));
    assert_eq!(root.data_lock(), base.join("data.lock"));
    assert_eq!(root.server_lock(), base.join("server.lock"));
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
