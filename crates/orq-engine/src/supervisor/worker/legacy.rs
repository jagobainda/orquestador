use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use chrono::{DateTime, SecondsFormat, SubsecRound, Utc};
use serde_json::{Map, Value};

pub(super) fn now() -> DateTime<Utc> {
    Utc::now().trunc_subsecs(0)
}

pub(super) fn iso(time: DateTime<Utc>) -> String {
    time.to_rfc3339_opts(SecondsFormat::Secs, false)
}

pub(super) fn path_text(path: &Path) -> String {
    path.components().collect::<PathBuf>().display().to_string()
}

pub(super) fn suffixed(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

pub(super) fn text_file(text: &str) -> String {
    if cfg!(windows) {
        text.replace('\n', "\r\n")
    } else {
        text.to_owned()
    }
}

pub(super) fn read_briefs(paths: &[PathBuf]) -> io::Result<String> {
    let texts = paths
        .iter()
        .map(|path| {
            fs::read_to_string(path).map(|text| text.replace("\r\n", "\n").replace('\r', "\n"))
        })
        .collect::<io::Result<Vec<_>>>()?;
    Ok(texts.join("\n\n"))
}

pub(super) fn write_meta(path: &Path, meta: &Map<String, Value>) -> io::Result<()> {
    let staging = path.with_extension("tmp");
    let json = serde_json::to_string_pretty(meta).map_err(io::Error::other)?;
    fs::write(&staging, text_file(&json))?;
    fs::rename(staging, path)
}
