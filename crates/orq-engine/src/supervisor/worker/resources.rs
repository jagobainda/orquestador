use std::fs;
use std::io;
use std::path::{Component, PathBuf};

use crate::store::config::write_atomic;
use crate::store::paths::DataRoot;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderResource {
    pub path: PathBuf,
    pub bytes: &'static [u8],
}

pub(super) fn materialize(root: &DataRoot, resources: &[ProviderResource]) -> io::Result<()> {
    let base = root.resources();
    for resource in resources {
        let inside = resource.path.strip_prefix(&base).is_ok_and(|relative| {
            relative.components().next().is_some()
                && relative
                    .components()
                    .all(|component| matches!(component, Component::Normal(_)))
        });
        if !inside {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "recurso de proveedor fuera de {}: {}",
                    base.display(),
                    resource.path.display()
                ),
            ));
        }
        if fs::read(&resource.path).is_ok_and(|current| current == resource.bytes) {
            continue;
        }
        write_atomic(&resource.path, resource.bytes)?;
    }
    Ok(())
}
