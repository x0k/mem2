//! The single error type the HTTP layer answers with.
//!
//! Every failure becomes the same JSON shape — `{"error": "<code>", "message":
//! "<text>"}` — so a client can branch on `error` and a human can read `message`.
//! Internal failures deliberately do not forward the underlying message: SQLite and
//! HTTP upstream errors say things like `no such column`, which is useless to a
//! caller and occasionally reveals more about the schema than is useful. They are
//! logged in full, with `tracing`, at the point they happen.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use utoipa::ToSchema;

#[derive(Debug)]
pub struct ApiError {
    status: StatusCode,
    code: &'static str,
    message: String,
}

impl ApiError {
    pub fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
        }
    }

    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "bad_request", message)
    }

    pub fn unauthorized(message: impl Into<String>) -> Self {
        Self::new(StatusCode::UNAUTHORIZED, "unauthorized", message)
    }

    pub fn forbidden(message: impl Into<String>) -> Self {
        Self::new(StatusCode::FORBIDDEN, "forbidden", message)
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, "not_found", message)
    }

    pub fn service_unavailable(message: impl Into<String>) -> Self {
        Self::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "service_unavailable",
            message,
        )
    }

    /// A failure that is the service's problem, not the caller's.
    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, "internal", message)
    }

    pub fn status(&self) -> StatusCode {
        self.status
    }

    pub fn code(&self) -> &'static str {
        self.code
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

/// The one error shape every failure answers with: a stable machine-readable
/// `error` code clients can branch on, and a human-readable `message`.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ApiErrorBody {
    pub error: String,
    pub message: String,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = ApiErrorBody {
            error: self.code.to_string(),
            message: self.message,
        };
        (self.status, axum::Json(body)).into_response()
    }
}

/// Handlers that only call SQLite can use `?`. Anything that is not a typed error
/// by the time it reaches here is an internal one, and is logged rather than shown.
impl From<anyhow::Error> for ApiError {
    fn from(err: anyhow::Error) -> Self {
        tracing::error!(error = format!("{err:#}"), "request failed");
        Self::internal("the request failed")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_constructor_carries_its_status_and_code() {
        let cases = [
            ApiError::bad_request("x"),
            ApiError::unauthorized("x"),
            ApiError::forbidden("x"),
            ApiError::not_found("x"),
            ApiError::service_unavailable("x"),
            ApiError::internal("x"),
        ];
        let statuses = [
            StatusCode::BAD_REQUEST,
            StatusCode::UNAUTHORIZED,
            StatusCode::FORBIDDEN,
            StatusCode::NOT_FOUND,
            StatusCode::SERVICE_UNAVAILABLE,
            StatusCode::INTERNAL_SERVER_ERROR,
        ];
        for (err, status) in cases.iter().zip(statuses) {
            assert_eq!(err.status(), status, "{err:?}");
            assert_eq!(err.message(), "x");
        }
        assert_eq!(ApiError::bad_request("x").code(), "bad_request");
        assert_eq!(ApiError::internal("x").code(), "internal");
    }

    #[test]
    fn an_internal_error_does_not_leak_the_underlying_message() {
        let err = ApiError::from(anyhow::anyhow!("no such column: fts_body"));
        assert_eq!(err.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(err.message(), "the request failed");
    }
}
