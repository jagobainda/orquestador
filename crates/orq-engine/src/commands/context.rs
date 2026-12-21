use std::cell::Cell;

use orq_core::config::{Budget, Config, ConfigError, Policy, load, parse_document};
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

    pub fn installed_families(&self) -> InstalledFamilies {
        let installed = read(&self.root.files(&Overrides::default()))
            .ok()
            .and_then(|document| {
                load(
                    &document.providers,
                    &document.policy,
                    &self.registry.validation(),
                )
                .ok()
            });
        match installed {
            Some((config, policy)) => InstalledFamilies::new(Some((config, &policy))),
            None => InstalledFamilies::new(None),
        }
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
