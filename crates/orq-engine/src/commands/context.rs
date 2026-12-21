use std::cell::Cell;
use std::fmt::Display;
use std::fs;
use std::io;
use std::path::Path;

use orq_core::config::{
    Budget, Config, ConfigError, Policy, load, load_policy, load_providers, parse_document,
};
use orq_core::provider::ProviderDescriptor;
use orq_core::selection::InstalledFamilies;

use crate::providers::Registry;
use crate::store::config::{ConfigDocument, ConfigStoreError, read};
use crate::store::history::{History, HistoryError};
use crate::store::paths::{DataFiles, DataRoot, Overrides, SharedLock};
use crate::store::portable;

pub struct CommandContext {
    pub root: DataRoot,
    pub files: DataFiles,
    pub document: ConfigDocument,
    pub config: Config,
    pub policy: Policy,
    pub registry: Registry<'static>,
    lock: Cell<Option<SharedLock>>,
}

impl CommandContext {
    pub fn load(
        root: &DataRoot,
        overrides: Overrides<'_>,
        registry: &Registry<'static>,
    ) -> Result<Self, ConfigStoreError> {
        let files = root.files(&overrides);
        let uses_root = [&files.providers, &files.policy, &files.history]
            .into_iter()
            .any(|path| root.holds(path));
        let lock = uses_root
            .then(|| portable::lock_shared(root))
            .transpose()
            .map_err(|source| ConfigStoreError::Io {
                path: root.data_lock(),
                source,
            })?;
        let document = read(&files)?;
        let (config, policy) = load(
            &document.providers,
            &document.policy,
            &registry.validation(),
        )?;
        Ok(Self {
            root: root.clone(),
            files,
            document,
            config,
            policy,
            registry: *registry,
            lock: Cell::new(lock),
        })
    }

    pub fn release_lock(&self) {
        drop(self.lock.take());
    }

    pub fn read_history(&self) -> Result<Option<History>, HistoryError> {
        History::open_read(&self.files.history)
    }

    pub fn write_history(&self) -> Result<History, HistoryError> {
        History::open(&self.files.history)
    }

    pub fn budgets_in_document_order(&self) -> Result<Vec<(&str, &Budget)>, ConfigError> {
        let document = parse_document(&self.document.providers, "proveedores.json")?;
        Ok(document["presupuestos"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(id, _)| self.config.budgets.get_key_value(id))
            .map(|(id, budget)| (id.as_str(), budget))
            .collect())
    }

    pub fn installed_families(&self) -> Result<InstalledFamilies, String> {
        let lock = (!self.holds_lock() && self.root.path().is_dir())
            .then(|| portable::lock_shared(&self.root))
            .transpose()
            .map_err(|error| installed_error(&self.root.data_lock(), error))?;
        let registry = self.registry.validation();
        let config = read_installed(&self.root.providers(), |text| {
            load_providers(text, &registry)
        })?;
        let policy = read_installed(&self.root.policy(), load_policy)?;
        drop(lock);
        Ok(InstalledFamilies::new(config, policy.as_ref()))
    }

    fn holds_lock(&self) -> bool {
        let lock = self.lock.take();
        let held = lock.is_some();
        self.lock.set(lock);
        held
    }

    pub fn descriptors(&self) -> Vec<ProviderDescriptor> {
        self.registry.descriptors().copied().collect()
    }

    pub fn escalation_causes(&self) -> Vec<&str> {
        self.policy
            .escalation
            .causes
            .keys()
            .map(String::as_str)
            .collect()
    }

    pub fn uses_default_config(&self) -> bool {
        self.files.providers == self.root.providers()
    }
}

fn read_installed<T>(
    path: &Path,
    load: impl FnOnce(&str) -> Result<T, ConfigError>,
) -> Result<Option<T>, String> {
    match fs::read_to_string(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(installed_error(path, error)),
        Ok(text) => load(&text)
            .map(Some)
            .map_err(|error| installed_error(path, error)),
    }
}

fn installed_error(path: &Path, error: impl Display) -> String {
    format!(
        "no se puede usar {} de la raíz de datos: {error}",
        path.display()
    )
}
