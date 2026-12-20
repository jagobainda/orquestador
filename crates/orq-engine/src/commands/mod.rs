pub mod awake;
pub mod capacity;
pub mod check;
pub mod context;
pub mod launch;
pub mod models;
mod night;
pub mod plan;
pub mod progress;
pub mod provider;
pub mod quota;
pub mod record;
pub mod validate;
pub mod wait;

use std::io;

use orq_core::config::LookupError;

use crate::providers::AdapterError;
use crate::store::config::ConfigStoreError;
use crate::store::history::HistoryError;
use crate::supervisor::worker::LaunchError;

#[derive(Debug, thiserror::Error)]
pub enum CommandError {
    #[error("{0}")]
    Rejected(String),
    #[error("{0}")]
    Exit(String),
    #[error("{0}")]
    Invalid(String),
    #[error(transparent)]
    Adapter(#[from] AdapterError),
    #[error(transparent)]
    Lookup(#[from] LookupError),
    #[error(transparent)]
    History(#[from] HistoryError),
    #[error(transparent)]
    Config(#[from] ConfigStoreError),
    #[error(transparent)]
    Launch(#[from] LaunchError),
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}
