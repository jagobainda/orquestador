use std::fs::File;
use std::io::{self, Cursor, Read, Write};
use std::path::Path;

use zip::result::ZipError;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use super::{
    ARCHIVE_LIMIT, EXPANDED_LIMIT, HISTORY, MANIFEST, Manifest, POLICY, PROVIDERS, PortableError,
    invalid,
};

const ENTRIES: [&str; 4] = [MANIFEST, PROVIDERS, POLICY, HISTORY];

pub(super) fn write(
    manifest: &Manifest,
    providers: &str,
    policy: &str,
    history: &Path,
) -> Result<Vec<u8>, PortableError> {
    let manifest = serde_json::to_vec(manifest).expect("manifest serializes");
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let sources: [(&str, Box<dyn Read>); 4] = [
        (MANIFEST, Box::new(manifest.as_slice())),
        (PROVIDERS, Box::new(providers.as_bytes())),
        (POLICY, Box::new(policy.as_bytes())),
        (HISTORY, Box::new(File::open(history)?)),
    ];
    for (name, mut source) in sources {
        zip.start_file(name, options).map_err(io::Error::other)?;
        io::copy(&mut source, &mut zip)?;
    }
    Ok(zip.finish().map_err(io::Error::other)?.into_inner())
}

pub(super) fn extract(archive: &[u8], dir: &Path) -> Result<(), PortableError> {
    if archive.len() as u64 > ARCHIVE_LIMIT {
        return Err(invalid("el archivo supera el límite de 100 MiB"));
    }
    let mut zip = ZipArchive::new(Cursor::new(archive)).map_err(corrupt)?;
    if zip.has_duplicate_names() {
        return Err(invalid("el archivo contiene entradas duplicadas"));
    }
    if zip.len() != ENTRIES.len() {
        return Err(invalid(format!(
            "el archivo debe contener exactamente {}",
            ENTRIES.join(", ")
        )));
    }
    let mut declared = 0u64;
    let mut entries = Vec::with_capacity(ENTRIES.len());
    for index in 0..zip.len() {
        let entry = zip.by_index_data(index).map_err(corrupt)?;
        let name = ENTRIES
            .into_iter()
            .find(|name| name.as_bytes() == entry.name_raw())
            .ok_or_else(|| invalid("el archivo contiene una entrada no permitida"))?;
        if entry.encrypted() {
            return Err(invalid(format!("{name}: no se admiten entradas cifradas")));
        }
        if !entry.is_file() {
            return Err(invalid(format!(
                "{name}: solo se admiten archivos normales, no enlaces ni carpetas"
            )));
        }
        declared = declared.saturating_add(entry.size());
        entries.push((index, name));
    }
    if declared > EXPANDED_LIMIT {
        return Err(invalid(
            "el contenido descomprimido supera el límite de 256 MiB",
        ));
    }
    for (index, name) in entries {
        let entry = zip.by_index(index).map_err(corrupt)?;
        unpack(entry, name, &mut File::create_new(dir.join(name))?)?;
    }
    Ok(())
}

fn unpack(mut entry: impl Read, name: &str, file: &mut File) -> Result<(), PortableError> {
    let mut buffer = vec![0; 64 * 1024];
    loop {
        let read = entry
            .read(&mut buffer)
            .map_err(|error| invalid(format!("{name} está dañado: {error}")))?;
        if read == 0 {
            return Ok(file.sync_all()?);
        }
        file.write_all(&buffer[..read])?;
    }
}

fn corrupt(error: ZipError) -> PortableError {
    invalid(format!("archivo ZIP no válido: {error}"))
}
