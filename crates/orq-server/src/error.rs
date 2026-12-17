use std::fmt::Display;

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use orq_core::secrets::redact_secrets;
use orq_engine::commands::CommandError;
use orq_engine::store::config::ConfigStoreError;
use serde::Serialize;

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
                    message: redact_secrets(&message.into()).into_owned(),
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

    pub fn internal(cause: impl Display) -> Self {
        eprintln!("Error interno del servidor: {cause}");
        Self::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal_error",
            "Error interno del servidor.",
        )
    }

    pub fn rejected(rejection: impl IntoResponse) -> Self {
        Self::rejected_status(rejection.into_response().status())
    }

    pub(crate) fn rejected_status(status: StatusCode) -> Self {
        if status == StatusCode::PAYLOAD_TOO_LARGE {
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

#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error(
        "Otra instancia de Orquestador Desktop ya usa esta carpeta de datos. Usa la instancia abierta."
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
