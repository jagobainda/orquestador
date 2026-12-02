use std::fs;
use std::io;

use crate::providers::ProviderResource;
use crate::store::config::write_atomic;
use crate::store::paths::DataRoot;

pub(super) fn materialize(root: &DataRoot, resources: &[ProviderResource]) -> io::Result<()> {
    let base = root.resources();
    for resource in resources {
        if !resource.is_inside(&base) {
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
