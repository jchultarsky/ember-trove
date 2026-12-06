use axum::{
    Json,
    body::Body,
    extract::Request,
    http::{HeaderValue, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use common::EmberTroveError;
use serde_json::json;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ApiError {
    #[error("unauthorized: {0}")]
    Unauthorized(String),

    #[error("forbidden: {0}")]
    Forbidden(String),

    #[error("not found: {0}")]
    NotFound(String),

    #[error("conflict: {0}")]
    Conflict(String),

    #[error("validation error: {0}")]
    Validation(String),

    #[error("precondition failed: {0}")]
    PreconditionFailed(String),

    #[error("database error: {0}")]
    Database(#[from] sqlx::Error),

    #[error("storage error: {0}")]
    Storage(String),

    #[error("internal error: {0}")]
    Internal(String),

    /// An upstream service (Cognito) failed after part of the work landed.
    /// The message is written for the client and names no internal detail;
    /// the upstream error itself is logged where it happened.
    #[error("upstream error: {0}")]
    Upstream(String),
}

impl From<EmberTroveError> for ApiError {
    fn from(err: EmberTroveError) -> Self {
        match err {
            EmberTroveError::NotFound(msg) => Self::NotFound(msg),
            EmberTroveError::AlreadyExists(msg) => Self::Conflict(msg),
            EmberTroveError::Unauthorized(msg) => Self::Unauthorized(msg),
            EmberTroveError::Forbidden(msg) => Self::Forbidden(msg),
            EmberTroveError::Validation(msg) => Self::Validation(msg),
            EmberTroveError::PreconditionFailed(msg) => Self::PreconditionFailed(msg),
            EmberTroveError::Internal(msg) => Self::Internal(msg),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, message) = match &self {
            Self::Unauthorized(msg) => (StatusCode::UNAUTHORIZED, msg.clone()),
            Self::Forbidden(msg) => (StatusCode::FORBIDDEN, msg.clone()),
            Self::NotFound(msg) => (StatusCode::NOT_FOUND, msg.clone()),
            Self::Conflict(msg) => (StatusCode::CONFLICT, msg.clone()),
            Self::Validation(msg) => (StatusCode::UNPROCESSABLE_ENTITY, msg.clone()),
            Self::PreconditionFailed(msg) => (StatusCode::PRECONDITION_FAILED, msg.clone()),
            Self::Database(err) => {
                tracing::error!(%err, "database error");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "database error".to_string(),
                )
            }
            Self::Storage(msg) => {
                tracing::error!(%msg, "storage error");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "storage error".to_string(),
                )
            }
            Self::Upstream(msg) => (StatusCode::BAD_GATEWAY, msg.clone()),
            Self::Internal(msg) => {
                tracing::error!(%msg, "internal error");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal error".to_string(),
                )
            }
        };
        (status, Json(json!({ "error": message }))).into_response()
    }
}

/// The most of a refusal's text that is read to answer it in JSON.
const REFUSAL_TEXT_LIMIT: usize = 4096;

/// Answers a client error written as plain text in the app's own shape,
/// `{"error": "…"}`, with its status and headers kept (#412, Muse's
/// observations 2 and 3). Axum's extractors (a query, a JSON body, a path
/// id, a body too large) and the rate limiter answer in plain text, which
/// a JSON client read as an empty body. The text says what is wrong
/// ("missing field `from`"); it goes back to the caller who sent the
/// request and is not logged. Anything else (JSON, an empty 404, a 5xx)
/// passes untouched.
pub async fn json_refusals(req: Request, next: Next) -> Response {
    let res = next.run(req).await;
    let plain = res
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("text/plain"));
    if !res.status().is_client_error() || !plain {
        return res;
    }
    let (mut parts, body) = res.into_parts();
    let text = match axum::body::to_bytes(body, REFUSAL_TEXT_LIMIT).await {
        Ok(bytes) => String::from_utf8_lossy(&bytes).trim().to_string(),
        Err(_) => String::new(),
    };
    let text = if text.is_empty() {
        parts
            .status
            .canonical_reason()
            .unwrap_or("request refused")
            .to_string()
    } else {
        text
    };
    parts.headers.remove(header::CONTENT_LENGTH);
    parts.headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    Response::from_parts(parts, Body::from(json!({ "error": text }).to_string()))
}
