//! Idempotency-Key header + request body hash. OWNER: Track 1.
//!
//! Track 3 uses these in `POST /payments`: same customer + same key returns the
//! first result; the same key with a different `request_hash` is a 409.

use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::app::AppState;
use crate::shared::error::{AppError, AppResult};

pub const IDEMPOTENCY_HEADER: &str = "Idempotency-Key";
/// Matches `payments.idempotency_key VARCHAR(100)`.
pub const MAX_IDEMPOTENCY_KEY_CHARS: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdempotencyKey(pub String);

impl FromRequestParts<AppState> for IdempotencyKey {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        _state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let key = parts
            .headers
            .get(IDEMPOTENCY_HEADER)
            .and_then(|value| value.to_str().ok())
            .map(str::trim)
            .filter(|key| !key.is_empty())
            .ok_or_else(|| AppError::BadRequest("Idempotency-Key header is required".into()))?;
        if key.chars().count() > MAX_IDEMPOTENCY_KEY_CHARS {
            return Err(AppError::BadRequest(format!(
                "Idempotency-Key must be at most {MAX_IDEMPOTENCY_KEY_CHARS} characters"
            )));
        }
        Ok(IdempotencyKey(key.to_string()))
    }
}

/// SHA-256 of the JSON body, lowercase hex (the 64-char `payments.request_hash`).
pub fn request_hash<T: Serialize>(body: &T) -> AppResult<String> {
    let bytes = serde_json::to_vec(body)
        .map_err(|error| AppError::Internal(format!("serialize request: {error}")))?;
    Ok(hex::encode(Sha256::digest(bytes)))
}
