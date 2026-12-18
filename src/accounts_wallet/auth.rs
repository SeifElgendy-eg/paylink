//! JWT authentication + password hashing. OWNER: Track 1.
//!
//! `AuthUser` is the extractor handlers use: it reads `Authorization: Bearer …`,
//! verifies the token and gives the handler the caller's account id and role.

use argon2::Argon2;
use argon2::password_hash::{
    PasswordHash, PasswordHasher, PasswordVerifier, SaltString, rand_core::OsRng,
};
use axum::extract::FromRequestParts;
use axum::http::header;
use axum::http::request::Parts;
use chrono::{DateTime, Duration, Utc};
use jsonwebtoken::{Algorithm, DecodingKey, EncodingKey, Header, Validation, decode, encode};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::accounts_wallet::AccountRole;
use crate::app::AppState;
use crate::shared::error::{AppError, AppResult};

/// Secret used by `AppState::from_pool` in tests. Production reads `JWT_SECRET`.
pub const TEST_JWT_SECRET: &str = "paylink-test-secret";

/// Tokens live for one day.
const TOKEN_TTL_HOURS: i64 = 24;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Claims {
    pub sub: Uuid,
    pub role: AccountRole,
    pub exp: usize,
}

/// Who is calling. Handlers take this as an extractor argument.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AuthUser {
    pub account_id: Uuid,
    pub role: AccountRole,
}

impl AuthUser {
    /// 403 unless the caller has one of `allowed` roles.
    pub fn require_role(&self, allowed: &[AccountRole]) -> AppResult<()> {
        if allowed.contains(&self.role) {
            Ok(())
        } else {
            Err(AppError::Forbidden)
        }
    }
}

impl FromRequestParts<AppState> for AuthUser {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let header = parts
            .headers
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .ok_or(AppError::Unauthorized)?;
        let token = header
            .strip_prefix("Bearer ")
            .or_else(|| header.strip_prefix("bearer "))
            .ok_or(AppError::Unauthorized)?
            .trim();

        let claims = decode_token(&state.jwt_secret, token)?;
        let blocked: Option<bool> =
            sqlx::query_scalar("SELECT is_blocked FROM accounts WHERE id = $1")
                .bind(claims.sub)
                .fetch_optional(&state.db)
                .await?;
        if blocked == Some(true) {
            return Err(AppError::Forbidden);
        }
        Ok(AuthUser {
            account_id: claims.sub,
            role: claims.role,
        })
    }
}

/// Mint an HS256 token for `account_id`. Expires 24 h after `now`.
pub fn issue_token(
    secret: &str,
    account_id: Uuid,
    role: AccountRole,
    now: DateTime<Utc>,
) -> String {
    let claims = Claims {
        sub: account_id,
        role,
        exp: (now + Duration::hours(TOKEN_TTL_HOURS)).timestamp() as usize,
    };
    encode(
        &Header::default(),
        &claims,
        &EncodingKey::from_secret(secret.as_bytes()),
    )
    .expect("JWT encoding cannot fail for our claims")
}

pub fn decode_token(secret: &str, token: &str) -> AppResult<Claims> {
    let data = decode::<Claims>(
        token,
        &DecodingKey::from_secret(secret.as_bytes()),
        &Validation::new(Algorithm::HS256),
    )
    .map_err(|_| AppError::Unauthorized)?;
    Ok(data.claims)
}

pub fn hash_password(plain: &str) -> AppResult<String> {
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(plain.as_bytes(), &salt)
        .map(|hash| hash.to_string())
        .map_err(|error| AppError::Internal(format!("password hashing failed: {error}")))
}

pub fn verify_password(plain: &str, hash: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(hash) else {
        return false;
    };
    Argon2::default()
        .verify_password(plain.as_bytes(), &parsed)
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_then_verify_succeeds() {
        let hash = hash_password("password123").unwrap();
        assert!(hash.starts_with("$argon2"));
        assert!(verify_password("password123", &hash));
    }

    #[test]
    fn verify_wrong_password_fails() {
        let hash = hash_password("password123").unwrap();
        assert!(!verify_password("wrong", &hash));
    }

    #[test]
    fn verify_malformed_hash_fails() {
        assert!(!verify_password("password123", "not-a-hash"));
    }
}
