use std::cell::Cell;

use orq_core::config::{Config, Policy, load};
use orq_core::provider::ProviderDescriptor;

use crate::providers::Registry;
use crate::store::config::{ConfigDocument, ConfigStoreError, read};
use crate::store::legacy::{History, HistoryError};
use crate::store::paths::{DataFiles, DataRoot, Overrides, SharedLock};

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
        let uses_root =
            overrides.config.is_none() || overrides.policy.is_none() || overrides.db.is_none();
        let lock = uses_root
            .then(|| root.lock_shared())
            .transpose()
            .map_err(|source| ConfigStoreError::Io {
                path: root.data_lock(),
                source,
            })?;
        let files = root.files(&overrides);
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
