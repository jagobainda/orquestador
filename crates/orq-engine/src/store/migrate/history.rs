use std::error::Error;
use std::fs;
use std::path::Path;

use super::{HISTORY, MigrateError};
use crate::store::portable::database;
use crate::store::quiescent::copy_quiescent;

pub(super) fn stage(source: &Path, staging: &Path, staged: &Path) -> Result<i64, MigrateError> {
    let unsafe_source = |error: Box<dyn Error + Send + Sync>| MigrateError::Snapshot {
        path: source.to_path_buf(),
        source: error,
    };
    let raw = staging.join("origen");
    fs::create_dir(&raw)?;
    let copy = raw.join(HISTORY);
    source
        .canonicalize()
        .and_then(|resolved| copy_quiescent(&resolved, &copy))
        .map_err(|error| unsafe_source(error.into()))?;
    database::snapshot(&copy, staged).map_err(|error| unsafe_source(error.into()))?;
    Ok(database::inspect(staged)?)
}
