use orq_core::config::{Config, Policy, load};
use orq_core::provider::ProviderDescriptor;

use crate::providers::Registry;
use crate::store::config::{ConfigStoreError, read};
use crate::store::legacy::{History, HistoryError};
use crate::store::paths::{DataFiles, DataRoot, Overrides, SharedLock};

pub struct CommandContext {
    pub files: DataFiles,
    pub config: Config,
    pub policy: Policy,
    pub registry: Registry<'static>,
    _lock: Option<SharedLock>,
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
            files,
            config,
            policy,
            registry: *registry,
            _lock: lock,
        })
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
}
