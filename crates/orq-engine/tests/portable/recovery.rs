use std::fs;

use orq_engine::store::config::{DEFAULT_POLICY, DEFAULT_PROVIDERS};
use orq_engine::store::legacy::History;
use orq_engine::store::paths::DataFiles;
use orq_engine::store::portable::{PortableError, recover, replace};
use serde_json::json;

use super::{Content, Fixture, PROVIDERS, entry, invalid};

fn edited(fixture: &Fixture) {
    fixture.write_config(
        &format!("{DEFAULT_PROVIDERS}\n"),
        &format!("{DEFAULT_POLICY}\n"),
    );
}

#[test]
fn stale_base_revision_is_rejected_without_changes() {
    let source = Fixture::seeded("a", 1);
    let target = Fixture::seeded("b", 2);
    let staged = target.stage(&source.export().unwrap()).unwrap();
    edited(&target);
    let before = target.content();

    assert!(matches!(target.commit(staged), Err(PortableError::Stale)));
    assert_eq!(target.content(), before);
    assert!(target.generations().is_empty());
}

#[test]
fn history_committed_after_the_preview_is_stale() {
    let source = Fixture::seeded("a", 1);
    let target = Fixture::seeded("b", 2);
    let staged = target.stage(&source.export().unwrap()).unwrap();
    let mut writer = History::open(&target.root.history()).unwrap();
    writer
        .ban_model("proveedor", "modelo", "", Some("solo en el wal"))
        .unwrap();
    let before = target.content();

    assert!(matches!(target.commit(staged), Err(PortableError::Stale)));
    drop(writer);
    assert_eq!(target.content(), before);
    assert!(target.generations().is_empty());
}

#[cfg(windows)]
#[test]
fn failure_midway_rolls_back_to_the_previous_state() {
    let source = Fixture::seeded("a", 1);
    let target = Fixture::seeded("b", 3);
    edited(&target);
    let before = target.content();
    let staged = target.stage(&source.export().unwrap()).unwrap();

    let policy = target.root.policy();
    let original = fs::metadata(&policy).unwrap().permissions();
    let mut locked = original.clone();
    locked.set_readonly(true);
    fs::set_permissions(&policy, locked).unwrap();
    let result = target.commit(staged);
    fs::set_permissions(&policy, original).unwrap();

    assert!(matches!(result, Err(PortableError::Io(_))), "{result:?}");
    assert_eq!(target.content(), before);
    let generations = target.generations();
    assert_eq!(generations.len(), 1);
    assert_eq!(Content::of(&generations[0]), before);
    assert!(!target.root.backups().join("replace.json").exists());
    let leftovers = fs::read_dir(target.root.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with(".tmp"))
        .count();
    assert_eq!(leftovers, 0);

    target.import(&source.export().unwrap()).unwrap();
    assert_eq!(target.content(), source.content());
}

#[test]
fn interrupted_replacement_is_recovered_before_the_next_operation() {
    let source = Fixture::seeded("a", 1);
    let target = Fixture::seeded("b", 2);
    edited(&target);
    let before = target.content();
    let backup = target.import(&source.export().unwrap()).unwrap();
    {
        let lock = target.root.lock_exclusive().unwrap();
        assert!(!recover(&lock, &target.root).unwrap());
    }
    let intent = target.root.backups().join("replace.json");
    let generation = json!({"generation": backup.file_name().unwrap().to_str().unwrap()});
    fs::write(&intent, generation.to_string()).unwrap();

    let archive = target.export().unwrap();
    assert!(!intent.exists());
    assert_eq!(target.content(), before);
    assert_eq!(entry(&archive, PROVIDERS), before.providers);

    target.import(&source.export().unwrap()).unwrap();
    fs::write(&intent, generation.to_string()).unwrap();
    let lock = target.root.lock_exclusive().unwrap();
    assert!(recover(&lock, &target.root).unwrap());
    drop(lock);
    assert_eq!(target.content(), before);
}

#[test]
fn recovery_intent_cannot_point_outside_backups() {
    let target = Fixture::seeded("b", 1);
    fs::create_dir_all(target.root.backups()).unwrap();
    fs::write(
        target.root.backups().join("replace.json"),
        r#"{"generation":"../fuera"}"#,
    )
    .unwrap();
    let lock = target.root.lock_exclusive().unwrap();
    assert!(invalid(recover(&lock, &target.root)).contains("replace.json"));
}

#[test]
fn replace_primitive_swaps_quiescent_files_and_backs_up() {
    let source = Fixture::seeded("a", 2);
    let target = Fixture::seeded("b", 1);
    edited(&target);
    let before = target.content();
    let sources = DataFiles {
        providers: source.root.providers(),
        policy: source.root.policy(),
        history: source.root.history(),
    };

    let lock = target.root.lock_exclusive().unwrap();
    let backup = replace(&lock, &target.root, &sources).unwrap();
    drop(lock);

    assert_eq!(target.content(), source.content());
    assert_eq!(Content::of(&backup), before);
}
