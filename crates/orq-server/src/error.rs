use std::fmt::Display;

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use orq_engine::commands::CommandError;
use orq_engine::selection_queries::QueryError;
use orq_engine::store::app::AppStoreError;
use orq_engine::store::config::ConfigStoreError;
use orq_engine::store::portable::PortableError;
use serde::Serialize;

use crate::host::HostError;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ErrorBody {
    pub error: ErrorDetail,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ErrorDetail {
    pub code: &'static str,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiError {
    pub status: StatusCode,
    pub body: ErrorBody,
}

impl ApiError {
    pub fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            body: ErrorBody {
                error: ErrorDetail {
                    code,
                    message: message.into(),
                },
            },
        }
    }

    pub fn not_found() -> Self {
        Self::new(StatusCode::NOT_FOUND, "not_found", "No encontrado.")
    }

    pub fn invalid_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "invalid_request", message)
    }

    pub fn conflict(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(StatusCode::CONFLICT, code, message)
    }

    pub fn invalid_data(message: impl Into<String>) -> Self {
        Self::new(StatusCode::UNPROCESSABLE_ENTITY, "invalid_data", message)
    }

    pub fn run_inactive() -> Self {
        Self::conflict("run_inactive", HostError::Inactive.to_string())
    }

    pub fn run_not_paused() -> Self {
        Self::conflict("run_not_paused", HostError::NotPaused.to_string())
    }

    pub fn host_busy() -> Self {
        Self::conflict(
            "host_busy",
            "Hay ejecuciones activas. Espera a que terminen para importar.",
        )
    }

    pub fn project_busy() -> Self {
        Self::conflict(
            "project_busy",
            "Este proyecto ya tiene un orquestador activo. Detenlo o espera a que termine.",
        )
    }

    pub fn invalid_model(model: &str) -> Self {
        Self::new(
            StatusCode::BAD_REQUEST,
            "invalid_model",
            format!("El modelo «{model}» no está habilitado para el orquestador."),
        )
    }

    pub fn internal(cause: impl Display) -> Self {
        eprintln!("Error interno del servidor: {cause}");
        Self::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal_error",
            "Error interno del servidor.",
        )
    }

    pub fn rejected(rejection: impl IntoResponse) -> Self {
        if rejection.into_response().status() == StatusCode::PAYLOAD_TOO_LARGE {
            Self::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                "body_too_large",
                "El cuerpo de la petición es demasiado grande.",
            )
        } else {
            Self::invalid_request("La petición no es válida.")
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(self.body)).into_response()
    }
}

impl From<AppStoreError> for ApiError {
    fn from(error: AppStoreError) -> Self {
        match error {
            AppStoreError::NotFound(_) => Self::not_found(),
            other => Self::internal(other),
        }
    }
}

impl From<HostError> for ApiError {
    fn from(error: HostError) -> Self {
        let message = error.to_string();
        match error {
            HostError::Inactive => Self::run_inactive(),
            HostError::Paused => Self::conflict("run_paused", message),
            HostError::NotPaused => Self::run_not_paused(),
            HostError::StaleInteraction => Self::conflict("interaction_stale", message),
            HostError::MessageConflict => Self::conflict("message_conflict", message),
            HostError::InvalidAnswer(_) => Self::invalid_request(message),
            HostError::QueueFull => {
                Self::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", message)
            }
            HostError::Unavailable(_) | HostError::Protocol(_) => Self::internal(message),
        }
    }
}

impl From<ConfigStoreError> for ApiError {
    fn from(error: ConfigStoreError) -> Self {
        let message = error.to_string();
        match error {
            ConfigStoreError::Conflict => Self::conflict("revision_conflict", message),
            ConfigStoreError::UnknownProvider(_) => Self::not_found(),
            ConfigStoreError::Unverified(_) => Self::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "provider_unverified",
                message,
            ),
            ConfigStoreError::Invalid(_) => Self::invalid_data(message),
            ConfigStoreError::Io { .. } => Self::internal(message),
        }
    }
}

impl From<CommandError> for ApiError {
    fn from(error: CommandError) -> Self {
        match error {
            CommandError::Config(error) => error.into(),
            other => Self::internal(other),
        }
    }
}

impl From<QueryError> for ApiError {
    fn from(error: QueryError) -> Self {
        match error {
            QueryError::History(error) => Self::internal(error),
            other => Self::invalid_data(other.to_string()),
        }
    }
}

impl From<PortableError> for ApiError {
    fn from(error: PortableError) -> Self {
        let message = error.to_string();
        match error {
            PortableError::Stale => Self::conflict("import_stale", message),
            PortableError::Invalid(_) | PortableError::Unsafe(_) => Self::invalid_data(message),
            PortableError::Config(error) => error.into(),
            _ => Self::internal(message),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error(
        "Ya hay un servidor de Orquestador Desktop usando esta carpeta de datos. Para trabajar en varios proyectos a la vez, usa la instancia abierta."
    )]
    Locked,
    #[error("No se pudo abrir el puerto {0} en 127.0.0.1.")]
    Port(u16),
    #[error("No se pudo preparar la carpeta de datos: {0}")]
    Data(String),
}

impl StartError {
    pub fn data(cause: impl Display) -> Self {
        Self::Data(cause.to_string())
    }
}
