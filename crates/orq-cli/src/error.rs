use std::fmt::{self, Write};

use clap::error::{ContextKind, ContextValue, ErrorKind};
use orq_core::schedule::ScheduleError;
use orq_core::selection::SelectionError;
use orq_engine::commands::CommandError;
use orq_engine::selection_queries::QueryError;
use orq_engine::store::config::ConfigStoreError;
use orq_engine::store::history::HistoryError;
use orq_engine::store::paths::PathError;
use orq_engine::supervisor::worker::LaunchError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliError {
    pub code: u8,
    pub message: String,
}

impl CliError {
    pub fn runtime(message: impl Into<String>) -> Self {
        Self {
            code: 1,
            message: message.into(),
        }
    }

    pub fn rejected(message: impl Into<String>) -> Self {
        Self {
            code: 2,
            message: message.into(),
        }
    }

    pub fn exit(code: u8) -> Self {
        Self {
            code,
            message: String::new(),
        }
    }

    fn prefixed_runtime(error: impl fmt::Display) -> Self {
        Self::runtime(format!("error: {error}"))
    }

    fn prefixed_rejected(error: impl fmt::Display) -> Self {
        Self::rejected(format!("error: {error}"))
    }
}

impl fmt::Display for CliError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for CliError {}

impl From<ScheduleError> for CliError {
    fn from(error: ScheduleError) -> Self {
        Self::prefixed_rejected(error)
    }
}

impl From<PathError> for CliError {
    fn from(error: PathError) -> Self {
        Self::prefixed_rejected(error)
    }
}

impl From<ConfigStoreError> for CliError {
    fn from(error: ConfigStoreError) -> Self {
        match error {
            ConfigStoreError::Invalid(error) => Self::rejected(error.to_string()),
            ConfigStoreError::UnknownProvider(_) | ConfigStoreError::Unverified(_) => {
                Self::prefixed_rejected(error)
            }
            error => Self::prefixed_runtime(error),
        }
    }
}

fn is_rejection(error: &HistoryError) -> bool {
    match error {
        HistoryError::Rejected(_) | HistoryError::MissingKey(_) => true,
        HistoryError::Cleanup {
            primary: Some(primary),
            ..
        } => is_rejection(primary),
        _ => false,
    }
}

impl From<HistoryError> for CliError {
    fn from(error: HistoryError) -> Self {
        if is_rejection(&error) {
            Self::prefixed_rejected(error)
        } else {
            Self::prefixed_runtime(error)
        }
    }
}

impl From<QueryError> for CliError {
    fn from(error: QueryError) -> Self {
        match error {
            QueryError::Selection(SelectionError::UnknownFailureCause { .. }) => {
                Self::runtime(error.to_string())
            }
            QueryError::History(error) => error.into(),
            QueryError::Selection(
                SelectionError::MissingKey(_) | SelectionError::UnknownCriticality(_),
            )
            | QueryError::Lookup(_)
            | QueryError::Rejected(_) => Self::prefixed_rejected(error),
            error => Self::prefixed_runtime(error),
        }
    }
}

impl From<LaunchError> for CliError {
    fn from(error: LaunchError) -> Self {
        match error {
            LaunchError::Adapter(_) | LaunchError::Rejected(_) => Self::prefixed_rejected(error),
            LaunchError::Native => Self::runtime(error.to_string()),
            LaunchError::History(error) => error.into(),
            LaunchError::Io(error) => error.into(),
        }
    }
}

impl From<CommandError> for CliError {
    fn from(error: CommandError) -> Self {
        match error {
            CommandError::Rejected(_) | CommandError::Adapter(_) | CommandError::Lookup(_) => {
                Self::prefixed_rejected(error)
            }
            CommandError::Exit(message) => Self::runtime(message),
            CommandError::History(error) => error.into(),
            CommandError::Config(error) => error.into(),
            CommandError::Launch(error) => error.into(),
            CommandError::Invalid(_) | CommandError::Io(_) | CommandError::Json(_) => {
                Self::prefixed_runtime(error)
            }
        }
    }
}

pub fn usage_message(error: &clap::Error) -> String {
    let text = |kind| match error.get(kind) {
        Some(ContextValue::String(value)) => Some(value.as_str()),
        _ => None,
    };
    let list = |kind| match error.get(kind) {
        Some(ContextValue::Strings(values)) => values.join(", "),
        _ => String::new(),
    };
    let argument = text(ContextKind::InvalidArg).unwrap_or_default();
    let value = text(ContextKind::InvalidValue).unwrap_or_default();
    let mut message = match error.kind() {
        ErrorKind::InvalidValue if value.is_empty() => {
            format!("'{argument}' necesita un valor y no se ha indicado ninguno")
        }
        ErrorKind::InvalidValue | ErrorKind::ValueValidation => {
            format!("valor no válido '{value}' para '{argument}'")
        }
        ErrorKind::UnknownArgument => format!("argumento inesperado '{argument}'"),
        ErrorKind::InvalidSubcommand => format!(
            "orden no reconocida '{}'",
            text(ContextKind::InvalidSubcommand).unwrap_or_default()
        ),
        ErrorKind::MissingRequiredArgument => match error.get(ContextKind::InvalidArg) {
            Some(ContextValue::Strings(arguments)) => {
                let mut missing = String::from("faltan argumentos obligatorios:");
                for argument in arguments {
                    let _ = write!(missing, "\n  {argument}");
                }
                missing
            }
            _ => "faltan argumentos obligatorios".into(),
        },
        ErrorKind::MissingSubcommand | ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand => {
            format!(
                "'{}' necesita una orden",
                text(ContextKind::InvalidSubcommand).unwrap_or("orq")
            )
        }
        ErrorKind::ArgumentConflict => {
            format!("el argumento '{argument}' no se puede repetir ni combinar así")
        }
        ErrorKind::TooManyValues => {
            format!("valor inesperado '{value}' para '{argument}'")
        }
        ErrorKind::InvalidUtf8 => "argumento con UTF-8 no válido".into(),
        _ => format!("argumentos no válidos para '{argument}'"),
    };
    for (kind, label) in [
        (ContextKind::ValidValue, "valores posibles"),
        (ContextKind::ValidSubcommand, "órdenes"),
    ] {
        let values = list(kind);
        if !values.is_empty() {
            let _ = write!(message, "\n  [{label}: {values}]");
        }
    }
    let suggestions = [
        ContextKind::SuggestedSubcommand,
        ContextKind::SuggestedArg,
        ContextKind::SuggestedValue,
    ]
    .into_iter()
    .filter_map(|kind| match error.get(kind) {
        Some(ContextValue::String(value)) => Some(value.clone()),
        Some(ContextValue::Strings(values)) => Some(values.join("', '")),
        _ => None,
    })
    .collect::<Vec<_>>();
    if !suggestions.is_empty() {
        message.push('\n');
    }
    for suggestion in suggestions {
        let _ = write!(message, "\n  consejo: ¿quisiste decir '{suggestion}'?");
    }
    if let Some(ContextValue::StyledStr(usage)) = error.get(ContextKind::Usage) {
        let usage = usage.to_string();
        if let Some(rest) = usage.strip_prefix("Usage:") {
            let _ = write!(message, "\n\nUso:{rest}");
        } else {
            let _ = write!(message, "\n\n{usage}");
        }
    }
    format!("error: {message}\n\nPara más información, prueba '--help'.\n")
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::path::PathBuf;

    use super::*;

    fn cleanup(primary: Option<HistoryError>) -> CliError {
        HistoryError::Cleanup {
            dir: PathBuf::from("copia"),
            source: io::Error::other("en uso"),
            primary: primary.map(Box::new),
        }
        .into()
    }

    #[test]
    fn cleanup_failure_keeps_the_main_error_code() {
        assert_eq!(
            cleanup(Some(HistoryError::Rejected("esquema".into()))).code,
            2
        );
        assert_eq!(
            cleanup(Some(HistoryError::Io(io::Error::other("e")))).code,
            1
        );
        assert_eq!(cleanup(None).code, 1);
    }
}
