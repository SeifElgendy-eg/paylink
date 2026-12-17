//! One error type for the whole API. Handlers return `Result<T, AppError>`.

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde_json::json;

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("not found: {0}")]
    NotFound(String),
    #[error("bad request: {0}")]
    BadRequest(String),
    #[error("unauthorized")]
    Unauthorized,
    #[error("forbidden")]
    Forbidden,
    #[error("conflict: {0}")]
    Conflict(String),
    /// Payment refused by a business rule (fraud, limits, funds). Clear reason for the customer.
    #[error("rejected: {0}")]
    Rejected(String),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    #[error("internal error: {0}")]
    Internal(String),
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        // The schema enforces many rules itself (unique phone/email, one
        // Idempotency-Key per customer, CHECKs). Those are the client's fault,
        // not a server crash: duplicates -> 409, broken rules -> 400.
        if let AppError::Database(sqlx::Error::Database(db)) = &self {
            let (status, message) = if db.is_unique_violation() {
                (StatusCode::CONFLICT, "already exists")
            } else if db.is_check_violation()
                || db.is_foreign_key_violation()
                || matches!(db.kind(), sqlx::error::ErrorKind::NotNullViolation)
            {
                (StatusCode::BAD_REQUEST, "invalid data")
            } else {
                (StatusCode::INTERNAL_SERVER_ERROR, "internal error")
            };
            return (status, Json(json!({ "error": message }))).into_response();
        }

        let status = match &self {
            AppError::NotFound(_) => StatusCode::NOT_FOUND,
            AppError::BadRequest(_) => StatusCode::BAD_REQUEST,
            AppError::Unauthorized => StatusCode::UNAUTHORIZED,
            AppError::Forbidden => StatusCode::FORBIDDEN,
            AppError::Conflict(_) => StatusCode::CONFLICT,
            AppError::Rejected(_) => StatusCode::UNPROCESSABLE_ENTITY,
            AppError::Database(_) | AppError::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        // Never leak database details to the client.
        let message = match &self {
            AppError::Database(_) => "internal error".to_string(),
            other => other.to_string(),
        };
        (status, Json(json!({ "error": message }))).into_response()
    }
}

pub type AppResult<T> = Result<T, AppError>;

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::error::{DatabaseError, ErrorKind};
    use std::borrow::Cow;

    /// Stand-in for a Postgres error, so the mapping is testable without a DB.
    #[derive(Debug)]
    struct FakeDbError(ErrorKind);

    impl std::fmt::Display for FakeDbError {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "fake database error")
        }
    }
    impl std::error::Error for FakeDbError {}

    impl DatabaseError for FakeDbError {
        fn message(&self) -> &str {
            "fake database error"
        }
        fn code(&self) -> Option<Cow<'_, str>> {
            None
        }
        fn as_error(&self) -> &(dyn std::error::Error + Send + Sync + 'static) {
            self
        }
        fn as_error_mut(&mut self) -> &mut (dyn std::error::Error + Send + Sync + 'static) {
            self
        }
        fn into_error(self: Box<Self>) -> Box<dyn std::error::Error + Send + Sync + 'static> {
            self
        }
        fn kind(&self) -> ErrorKind {
            match self.0 {
                ErrorKind::UniqueViolation => ErrorKind::UniqueViolation,
                ErrorKind::CheckViolation => ErrorKind::CheckViolation,
                ErrorKind::ForeignKeyViolation => ErrorKind::ForeignKeyViolation,
                ErrorKind::NotNullViolation => ErrorKind::NotNullViolation,
                _ => ErrorKind::Other,
            }
        }
    }

    fn status_for(kind: ErrorKind) -> StatusCode {
        let err = AppError::Database(sqlx::Error::Database(Box::new(FakeDbError(kind))));
        err.into_response().status()
    }

    #[test]
    fn duplicate_row_is_409_conflict() {
        // e.g. registering with a phone number that's already used (FR-1)
        assert_eq!(status_for(ErrorKind::UniqueViolation), StatusCode::CONFLICT);
    }

    #[test]
    fn broken_database_rule_is_400_bad_request() {
        assert_eq!(
            status_for(ErrorKind::CheckViolation),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            status_for(ErrorKind::ForeignKeyViolation),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            status_for(ErrorKind::NotNullViolation),
            StatusCode::BAD_REQUEST
        );
    }

    #[test]
    fn other_database_errors_stay_500() {
        assert_eq!(
            status_for(ErrorKind::Other),
            StatusCode::INTERNAL_SERVER_ERROR
        );
        let pool_closed = AppError::Database(sqlx::Error::PoolClosed);
        assert_eq!(
            pool_closed.into_response().status(),
            StatusCode::INTERNAL_SERVER_ERROR
        );
    }
}
