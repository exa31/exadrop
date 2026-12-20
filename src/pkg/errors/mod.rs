use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use chrono::Utc;
use serde::Serialize;
use thiserror::Error;

use crate::constants::codes::*;

#[derive(Debug, Serialize, Clone)]
pub struct ErrorResponse {
    pub message: String,
    pub success: bool,
    pub code: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub errors: Option<serde_json::Value>,
    pub timestamp: String,
}

#[derive(Debug, Error)]
pub enum AppError {
    #[error("Validation failed: {message}")]
    Validation {
        message: String,
        details: Option<serde_json::Value>,
    },

    #[error("Bad request: {0}")]
    BadRequest(String, String), // (message, code)

    #[error("Unauthorized: {0}")]
    Unauthorized(String, String), // (message, code)

    #[error("Forbidden: {0}")]
    Forbidden(String, String), // (message, code)

    #[error("Not found: {0}")]
    NotFound(String, String), // (message, code)

    #[error("Conflict: {0}")]
    Conflict(String, String), // (message, code)

    #[error("Too many requests: {0}")]
    TooManyRequests(String, String), // (message, code)

    #[error("Database error: {0}")]
    Database(#[from] sqlx::Error),

    #[error("Internal server error: {0}")]
    Internal(String),
}

impl AppError {
    pub fn bad_request(message: impl Into<String>, code: impl Into<String>) -> Self {
        Self::BadRequest(message.into(), code.into())
    }

    pub fn unauthorized(message: impl Into<String>, code: impl Into<String>) -> Self {
        Self::Unauthorized(message.into(), code.into())
    }

    pub fn forbidden(message: impl Into<String>, code: impl Into<String>) -> Self {
        Self::Forbidden(message.into(), code.into())
    }

    pub fn not_found(message: impl Into<String>, code: impl Into<String>) -> Self {
        Self::NotFound(message.into(), code.into())
    }

    pub fn conflict(message: impl Into<String>, code: impl Into<String>) -> Self {
        Self::Conflict(message.into(), code.into())
    }

    pub fn too_many_requests(message: impl Into<String>, code: impl Into<String>) -> Self {
        Self::TooManyRequests(message.into(), code.into())
    }

    pub fn validation(message: impl Into<String>, details: Option<serde_json::Value>) -> Self {
        Self::Validation {
            message: message.into(),
            details,
        }
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::Internal(message.into())
    }

    pub fn print_job_not_found() -> Self {
        Self::NotFound(
            "Print job not found".to_string(),
            CODE_PRINT_JOB_NOT_FOUND.to_string(),
        )
    }

    pub fn print_file_not_found() -> Self {
        Self::NotFound(
            "Print file not found".to_string(),
            CODE_PRINT_FILE_NOT_FOUND.to_string(),
        )
    }
}

/// Parses raw SQLite error codes into semantic HTTP responses.
pub fn parse_database_error(err: &sqlx::Error) -> (StatusCode, String, String) {
    if let sqlx::Error::Database(db_err) = err {
        if let Some(code) = db_err.code() {
            match code.as_ref() {
                // SQLite UNIQUE / PRIMARY KEY constraint violations
                "2067" | "1555" => {
                    return (
                        StatusCode::CONFLICT,
                        CODE_CONFLICT.to_string(),
                        "A record with this unique identifier already exists".to_string(),
                    );
                }
                // SQLite FOREIGN KEY constraint violation
                "787" => {
                    return (
                        StatusCode::BAD_REQUEST,
                        CODE_BAD_REQUEST.to_string(),
                        "Referenced resource does not exist".to_string(),
                    );
                }
                // SQLite NOT NULL constraint violation
                "1299" => {
                    return (
                        StatusCode::BAD_REQUEST,
                        CODE_BAD_REQUEST.to_string(),
                        "A required database field is missing".to_string(),
                    );
                }
                // SQLite CHECK constraint violation
                "275" => {
                    return (
                        StatusCode::BAD_REQUEST,
                        CODE_BAD_REQUEST.to_string(),
                        "Database check constraint violation".to_string(),
                    );
                }
                _ => {}
            }
        }
    }

    (
        StatusCode::INTERNAL_SERVER_ERROR,
        CODE_DATABASE_ERROR.to_string(),
        "Internal database error occurred".to_string(),
    )
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let (status, code, message, errors) = match self {
            Self::Validation { message, details } => (
                StatusCode::UNPROCESSABLE_ENTITY,
                CODE_VALIDATION_ERROR.to_string(),
                message,
                details,
            ),
            Self::BadRequest(msg, code) => (StatusCode::BAD_REQUEST, code, msg, None),
            Self::Unauthorized(msg, code) => (StatusCode::UNAUTHORIZED, code, msg, None),
            Self::Forbidden(msg, code) => (StatusCode::FORBIDDEN, code, msg, None),
            Self::NotFound(msg, code) => (StatusCode::NOT_FOUND, code, msg, None),
            Self::Conflict(msg, code) => (StatusCode::CONFLICT, code, msg, None),
            Self::TooManyRequests(msg, code) => (StatusCode::TOO_MANY_REQUESTS, code, msg, None),
            Self::Database(err) => {
                let (status, code, message) = parse_database_error(&err);
                if status == StatusCode::INTERNAL_SERVER_ERROR {
                    tracing::error!(error = %err, "Database error encountered");
                } else {
                    tracing::warn!(error = %err, code = %code, "Handled database constraint violation");
                }
                (status, code, message, None)
            }
            Self::Internal(msg) => {
                tracing::error!(error = %msg, "Internal error encountered");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    CODE_INTERNAL_ERROR.to_string(),
                    "Internal server error occurred".to_string(),
                    None,
                )
            }
        };

        let body = Json(ErrorResponse {
            message,
            success: false,
            code,
            errors,
            timestamp: Utc::now().to_rfc3339(),
        });

        (status, body).into_response()
    }
}
