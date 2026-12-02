use std::io::{Cursor, Write};

use orq_engine::store::legacy::{SCHEMA_V1, SCHEMA_V2, SCHEMA_V3};
use orq_engine::store::portable::ARCHIVE_LIMIT;
use serde_json::json;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use super::{
    Fixture, HISTORY, MANIFEST, POLICY, PROVIDERS, build, database_bytes, entries, invalid,
    rebuild, replace_entry,
};

struct Case {
    source: Fixture,
    archive: Vec<u8>,
}

impl Case {
    fn new() -> Self {
        let source = Fixture::seeded("a", 2);
        let archive = source.export().unwrap();
        Self { source, archive }
    }

    fn rejected(&self, archive: &[u8]) -> String {
        let target = Fixture::seeded("b", 1);
        let before = target.content();
        let message = invalid(target.stage(archive));
        assert_eq!(target.content(), before);
        assert!(target.generations().is_empty());
        message
    }

    fn renamed(&self, from: &str, to: &str) -> Vec<u8> {
        rebuild(&self.archive, |list| {
            list.iter_mut().find(|(name, _)| name == from).unwrap().0 = to.into();
        })
    }

    fn with_manifest(&self, manifest: serde_json::Value) -> Vec<u8> {
        replace_entry(
            &self.archive,
            MANIFEST,
            serde_json::to_vec(&manifest).unwrap(),
        )
    }

    fn with_history(&self, version: i64, setup: &str) -> Vec<u8> {
        let bytes = database_bytes(&self.source.scratch(), version, setup);
        replace_entry(&self.archive, HISTORY, bytes)
    }
}

fn central(archive: &[u8], name: &str) -> usize {
    (0..archive.len() - 46)
        .find(|&at| {
            archive[at..at + 4] == *b"PK\x01\x02" && {
                let length = u16::from_le_bytes([archive[at + 28], archive[at + 29]]) as usize;
                archive[at + 46..at + 46 + length] == *name.as_bytes()
            }
        })
        .unwrap()
}

fn local_data(archive: &[u8], name: &str) -> usize {
    let at = (0..archive.len() - 30)
        .find(|&at| {
            archive[at..at + 4] == *b"PK\x03\x04" && archive[at + 30..].starts_with(name.as_bytes())
        })
        .unwrap();
    let extra_length = u16::from_le_bytes([archive[at + 28], archive[at + 29]]) as usize;
    at + 30 + name.len() + extra_length
}

#[test]
fn traversal_absolute_and_unexpected_names_are_rejected() {
    let case = Case::new();
    for name in [
        "../proveedores.json",
        "..\\proveedores.json",
        "/proveedores.json",
        "C:/proveedores.json",
        "datos/proveedores.json",
        "Proveedores.json",
    ] {
        let message = case.rejected(&case.renamed(PROVIDERS, name));
        assert!(message.contains("no permitida"), "{name}: {message}");
    }
}

#[test]
fn entry_count_must_be_exactly_four() {
    let case = Case::new();
    let extra = rebuild(&case.archive, |list| {
        list.push(("notas.txt".into(), b"x".to_vec()))
    });
    let missing = rebuild(&case.archive, |list| {
        list.retain(|(name, _)| name != POLICY)
    });
    for archive in [extra, missing] {
        assert!(case.rejected(&archive).contains("exactamente"));
    }
}

#[test]
fn duplicate_entries_are_rejected() {
    let case = Case::new();
    let mut archive = case.renamed(POLICY, "proveedores.jsoX");
    let mut at = 0;
    while let Some(offset) = archive[at..]
        .windows(16)
        .position(|window| window == b"proveedores.jsoX")
    {
        archive[at + offset + 15] = b'n';
        at += offset + 16;
    }
    let copies = archive
        .windows(16)
        .filter(|window| *window == PROVIDERS.as_bytes())
        .count();
    assert_eq!(copies, 4);
    case.rejected(&archive);
}

#[test]
fn links_are_rejected() {
    let case = Case::new();
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default();
    for (name, bytes) in entries(&case.archive) {
        if name == POLICY {
            zip.add_symlink(name, "../../secreto", options).unwrap();
        } else {
            zip.start_file(name, options).unwrap();
            zip.write_all(&bytes).unwrap();
        }
    }
    let archive = zip.finish().unwrap().into_inner();
    assert!(case.rejected(&archive).contains("enlaces"));
}

#[test]
fn encrypted_entries_are_rejected() {
    let case = Case::new();
    let mut archive = case.archive.clone();
    let at = central(&archive, HISTORY);
    archive[at + 8] |= 1;
    assert!(case.rejected(&archive).contains("cifrad"));
}

#[test]
fn corrupted_entry_fails_its_checksum() {
    let case = Case::new();
    let list = entries(&case.archive);
    let borrowed: Vec<(&str, &[u8])> = list
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
        .collect();
    let mut archive = build(&borrowed, CompressionMethod::Stored);
    let at = local_data(&archive, PROVIDERS) + 5;
    archive[at] = if archive[at] == b' ' { b'\t' } else { b' ' };
    case.rejected(&archive);
}

#[test]
fn oversized_archives_and_expansion_are_rejected() {
    let case = Case::new();
    let huge = vec![0; ARCHIVE_LIMIT as usize + 1];
    assert!(case.rejected(&huge).contains("100 MiB"));

    let mut declared = case.archive.clone();
    let at = central(&declared, HISTORY) + 24;
    declared[at..at + 4].copy_from_slice(&(300u32 << 20).to_le_bytes());
    assert!(case.rejected(&declared).contains("256 MiB"));

    let mut understated = case.archive.clone();
    let at = central(&understated, HISTORY) + 24;
    understated[at..at + 4].copy_from_slice(&16u32.to_le_bytes());
    assert!(case.rejected(&understated).contains("dañado"));
}

#[test]
fn unsupported_manifest_versions_and_shapes_are_rejected() {
    let case = Case::new();
    let manifest = |format: u32, sqlite: i64| {
        json!({
            "format_version": format,
            "app_version": "0.1.0",
            "exported_at": "2026-12-02T18:00:00Z",
            "sqlite_user_version": sqlite
        })
    };
    assert!(
        case.rejected(&case.with_manifest(manifest(2, 3)))
            .contains("formato 2")
    );
    assert!(
        case.rejected(&case.with_manifest(manifest(1, 2)))
            .contains("declara")
    );
    let mut extra = manifest(1, 3);
    extra["firma"] = "x".into();
    case.rejected(&case.with_manifest(extra));
    let mut date = manifest(1, 3);
    date["exported_at"] = "ayer".into();
    assert!(
        case.rejected(&case.with_manifest(date))
            .contains("RFC 3339")
    );
}

#[test]
fn future_or_drifted_databases_are_rejected() {
    let case = Case::new();
    let current = format!("{SCHEMA_V1}{SCHEMA_V2}{SCHEMA_V3}");
    let future = case.with_history(4, &current);
    let future = replace_entry(
        &future,
        MANIFEST,
        serde_json::to_vec(&json!({
            "format_version": 1,
            "app_version": "9.0.0",
            "exported_at": "2026-12-02T18:00:00Z",
            "sqlite_user_version": 4
        }))
        .unwrap(),
    );
    assert!(case.rejected(&future).contains("esquema 4"));

    for drift in [
        format!("{current} CREATE TABLE extra (x TEXT);"),
        format!("{current} CREATE INDEX ix_extra ON tareas(rol);"),
        format!("{current} CREATE TRIGGER t AFTER INSERT ON tareas BEGIN DELETE FROM tareas; END;"),
        format!("{SCHEMA_V1}{SCHEMA_V2} ALTER TABLE asignaciones ADD COLUMN pid TEXT;"),
    ] {
        let message = case.rejected(&case.with_history(3, &drift));
        assert!(message.contains("no coincide"), "{drift}: {message}");
    }
}

#[test]
fn broken_foreign_keys_and_non_databases_are_rejected() {
    let case = Case::new();
    let broken = format!(
        "PRAGMA foreign_keys = OFF; {SCHEMA_V1}{SCHEMA_V2}{SCHEMA_V3}
         INSERT INTO tareas (ejecucion_id, id, rol, categorias, complejidad, criticidad)
         VALUES ('huerfana', 'T1', 'implementacion', '[]', 3, 'media');"
    );
    assert!(
        case.rejected(&case.with_history(3, &broken))
            .contains("claves externas")
    );

    let text = replace_entry(&case.archive, HISTORY, b"no es SQLite".to_vec());
    assert!(case.rejected(&text).contains("no es una base de datos"));
}

#[test]
fn invalid_configuration_is_rejected() {
    let case = Case::new();
    let archive = replace_entry(&case.archive, PROVIDERS, b"{}".to_vec());
    assert!(case.rejected(&archive).contains("Configuración no válida"));
    let archive = replace_entry(&case.archive, POLICY, vec![0xff, 0xfe]);
    assert!(case.rejected(&archive).contains("UTF-8"));
}
