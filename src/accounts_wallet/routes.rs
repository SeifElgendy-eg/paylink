//! HTTP endpoints for this module. Only this track edits this file.
//! Add routes with `.route("/path", get(handler))` on the Router below.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::accounts_wallet::auth::{AuthUser, hash_password, issue_token, verify_password};
use crate::accounts_wallet::service::DbWallet;
use crate::accounts_wallet::{AccountRole, LedgerEntryType, VerificationLevel, WalletService};
use crate::app::AppState;
use crate::audit::{ActorType, AuditEntry, record};
use crate::shared::error::{AppError, AppResult};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/auth/register", post(register))
        .route("/auth/login", post(login))
        .route("/accounts/{id}/verify", patch(verify))
        .route("/support/accounts/{id}/block", patch(block))
        .route("/wallets/me", get(wallet_me))
        .route("/wallets/top-up", post(top_up))
}

fn money_str(amount: Decimal) -> String {
    format!("{amount:.2}")
}

/// Character limits mirror the schema's VARCHAR sizes so over-long input is a
/// clean 400 before it reaches Postgres.
const MAX_FULL_NAME_CHARS: usize = 150;
const MAX_PHONE_CHARS: usize = 20;
const MAX_EMAIL_CHARS: usize = 150;
const MAX_PASSWORD_CHARS: usize = 128;
const MAX_IDENTIFIER_CHARS: usize = 150;
const MAX_REASON_CHARS: usize = 1_000;
const MAX_REFERENCE_CHARS: usize = 100;

fn non_empty(value: &str, field: &str) -> AppResult<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(AppError::BadRequest(format!("{field} is required")));
    }
    Ok(trimmed.to_string())
}

fn bounded(value: &str, field: &str, max_chars: usize) -> AppResult<String> {
    let value = non_empty(value, field)?;
    if value.chars().count() > max_chars {
        return Err(AppError::BadRequest(format!(
            "{field} must be at most {max_chars} characters"
        )));
    }
    Ok(value)
}

fn check_password_length(password: &str) -> AppResult<()> {
    if password.chars().count() > MAX_PASSWORD_CHARS {
        return Err(AppError::BadRequest(format!(
            "password must be at most {MAX_PASSWORD_CHARS} characters"
        )));
    }
    Ok(())
}

// ---------------------------------------------------------------- FR-1: register

#[derive(Debug, Deserialize, ToSchema)]
pub struct RegisterRequest {
    pub full_name: String,
    pub phone_number: String,
    pub email: String,
    pub password: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct RegisterResponse {
    pub account_id: Uuid,
}

#[utoipa::path(
    post,
    path = "/auth/register",
    request_body = RegisterRequest,
    responses(
        (status = 201, description = "Account and wallet created", body = RegisterResponse),
        (status = 409, description = "Phone or email already registered"),
    ),
    tag = "accounts"
)]
pub(crate) async fn register(
    State(state): State<AppState>,
    Json(req): Json<RegisterRequest>,
) -> AppResult<(StatusCode, Json<RegisterResponse>)> {
    let full_name = bounded(&req.full_name, "full_name", MAX_FULL_NAME_CHARS)?;
    let phone_number = bounded(&req.phone_number, "phone_number", MAX_PHONE_CHARS)?;
    let email = bounded(&req.email, "email", MAX_EMAIL_CHARS)?;
    if req.password.is_empty() {
        return Err(AppError::BadRequest("password is required".into()));
    }
    check_password_length(&req.password)?;
    let password_hash = hash_password(&req.password)?;

    let mut tx = state.db.begin().await?;
    let account_id: Uuid = sqlx::query_scalar(
        "INSERT INTO accounts (full_name, phone_number, email, password_hash, role, verification_level)
         VALUES ($1, $2, $3, $4, 'CUSTOMER', 'BASIC')
         RETURNING id",
    )
    .bind(&full_name)
    .bind(&phone_number)
    .bind(&email)
    .bind(&password_hash)
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query("INSERT INTO wallets (account_id) VALUES ($1)")
        .bind(account_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;

    Ok((StatusCode::CREATED, Json(RegisterResponse { account_id })))
}

// ------------------------------------------------------------------ FR-1: login

#[derive(Debug, Deserialize, ToSchema)]
pub struct LoginRequest {
    pub identifier: String,
    pub password: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct LoginResponse {
    pub account_id: Uuid,
    pub role: AccountRole,
    pub token: String,
}

#[utoipa::path(
    post,
    path = "/auth/login",
    request_body = LoginRequest,
    responses(
        (status = 200, description = "Logged in", body = LoginResponse),
        (status = 401, description = "Wrong identifier or password"),
        (status = 403, description = "Account is blocked"),
    ),
    tag = "accounts"
)]
pub(crate) async fn login(
    State(state): State<AppState>,
    Json(req): Json<LoginRequest>,
) -> AppResult<Json<LoginResponse>> {
    let identifier = bounded(&req.identifier, "identifier", MAX_IDENTIFIER_CHARS)?;
    check_password_length(&req.password)?;
    let row: Option<(Uuid, String, AccountRole, bool)> = sqlx::query_as(
        "SELECT id, password_hash, role, is_blocked
         FROM accounts
         WHERE email = $1 OR phone_number = $1",
    )
    .bind(&identifier)
    .fetch_optional(&state.db)
    .await?;

    let Some((account_id, password_hash, role, is_blocked)) = row else {
        return Err(AppError::Unauthorized);
    };
    if !verify_password(&req.password, &password_hash) {
        return Err(AppError::Unauthorized);
    }
    if is_blocked {
        return Err(AppError::Forbidden);
    }

    let token = issue_token(&state.jwt_secret, account_id, role, Utc::now());
    Ok(Json(LoginResponse {
        account_id,
        role,
        token,
    }))
}

// ------------------------------------------------------------- FR-2: verify

#[derive(Debug, Deserialize, ToSchema)]
pub struct ReasonRequest {
    pub reason: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct VerifyResponse {
    pub verification_level: VerificationLevel,
}

#[utoipa::path(
    patch,
    path = "/accounts/{id}/verify",
    params(("id" = Uuid, Path, description = "Account to verify")),
    request_body = ReasonRequest,
    responses(
        (status = 200, description = "Account is verified", body = VerifyResponse),
        (status = 403, description = "Support or admin only"),
        (status = 404, description = "Account not found"),
    ),
    tag = "accounts"
)]
pub(crate) async fn verify(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(account_id): Path<Uuid>,
    Json(req): Json<ReasonRequest>,
) -> AppResult<Json<VerifyResponse>> {
    auth.require_role(&[AccountRole::Support, AccountRole::Admin])?;
    let reason = bounded(&req.reason, "reason", MAX_REASON_CHARS)?;

    let mut tx = state.db.begin().await?;
    let current: Option<VerificationLevel> =
        sqlx::query_scalar("SELECT verification_level FROM accounts WHERE id = $1 FOR UPDATE")
            .bind(account_id)
            .fetch_optional(&mut *tx)
            .await?;
    let Some(current) = current else {
        return Err(AppError::NotFound(format!("account {account_id}")));
    };

    if current != VerificationLevel::Verified {
        sqlx::query("UPDATE accounts SET verification_level = 'VERIFIED' WHERE id = $1")
            .bind(account_id)
            .execute(&mut *tx)
            .await?;
        record(
            &mut tx,
            AuditEntry {
                actor_account_id: Some(auth.account_id),
                actor_type: ActorType::User,
                action: "ACCOUNT_VERIFIED".into(),
                entity_type: "ACCOUNT".into(),
                entity_id: account_id,
                reason,
            },
        )
        .await?;
    }
    tx.commit().await?;

    Ok(Json(VerifyResponse {
        verification_level: VerificationLevel::Verified,
    }))
}

// ------------------------------------------------------- FR-21: block/unblock

#[derive(Debug, Deserialize, ToSchema)]
pub struct BlockRequest {
    pub blocked: bool,
    pub reason: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct BlockResponse {
    pub blocked: bool,
}

#[utoipa::path(
    patch,
    path = "/support/accounts/{id}/block",
    params(("id" = Uuid, Path, description = "Account to block or unblock")),
    request_body = BlockRequest,
    responses(
        (status = 200, description = "Block state updated", body = BlockResponse),
        (status = 400, description = "Reason is required"),
        (status = 403, description = "Support or admin only"),
        (status = 404, description = "Account not found"),
    ),
    tag = "support"
)]
pub(crate) async fn block(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(account_id): Path<Uuid>,
    Json(req): Json<BlockRequest>,
) -> AppResult<Json<BlockResponse>> {
    auth.require_role(&[AccountRole::Support, AccountRole::Admin])?;
    let reason = bounded(&req.reason, "reason", MAX_REASON_CHARS)?;

    let mut tx = state.db.begin().await?;
    let updated: Option<Uuid> =
        sqlx::query_scalar("UPDATE accounts SET is_blocked = $2 WHERE id = $1 RETURNING id")
            .bind(account_id)
            .bind(req.blocked)
            .fetch_optional(&mut *tx)
            .await?;
    if updated.is_none() {
        return Err(AppError::NotFound(format!("account {account_id}")));
    }
    record(
        &mut tx,
        AuditEntry {
            actor_account_id: Some(auth.account_id),
            actor_type: ActorType::User,
            action: if req.blocked {
                "ACCOUNT_BLOCKED".into()
            } else {
                "ACCOUNT_UNBLOCKED".into()
            },
            entity_type: "ACCOUNT".into(),
            entity_id: account_id,
            reason,
        },
    )
    .await?;
    tx.commit().await?;

    Ok(Json(BlockResponse {
        blocked: req.blocked,
    }))
}

// ------------------------------------------------------------- FR-3: wallet

#[derive(Debug, Serialize, ToSchema)]
pub struct TransactionRow {
    #[serde(rename = "type")]
    pub entry_type: LedgerEntryType,
    pub amount: String,
    /// Payment status for payment-linked entries; top-ups are `COMPLETED`.
    pub status: String,
    pub reference: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct WalletResponse {
    pub available_balance: String,
    pub held_balance: String,
    pub transactions: Vec<TransactionRow>,
}

#[utoipa::path(
    get,
    path = "/wallets/me",
    responses(
        (status = 200, description = "Balance + history", body = WalletResponse),
        (status = 401, description = "Not logged in"),
    ),
    tag = "wallet"
)]
pub(crate) async fn wallet_me(
    State(state): State<AppState>,
    auth: AuthUser,
) -> AppResult<Json<WalletResponse>> {
    let mut conn = state.db.acquire().await?;
    let balance = DbWallet.balance(&mut conn, auth.account_id).await?;

    let rows: Vec<(LedgerEntryType, Decimal, String, DateTime<Utc>, String)> = sqlx::query_as(
        "SELECT le.type, le.amount, le.reference, le.created_at,
                COALESCE(p.status, 'COMPLETED') AS status
         FROM ledger_entries le
         JOIN wallets w ON w.id = le.wallet_id
         LEFT JOIN payments p ON p.id = le.payment_id
         WHERE w.account_id = $1
         ORDER BY le.created_at ASC, le.id ASC",
    )
    .bind(auth.account_id)
    .fetch_all(&mut *conn)
    .await?;

    let transactions = rows
        .into_iter()
        .map(
            |(entry_type, amount, reference, created_at, status)| TransactionRow {
                entry_type,
                amount: money_str(amount),
                status,
                reference,
                created_at,
            },
        )
        .collect();

    Ok(Json(WalletResponse {
        available_balance: money_str(balance.available),
        held_balance: money_str(balance.held),
        transactions,
    }))
}

// -------------------------------------------------------------- FR-4: top-up

#[derive(Debug, Deserialize, ToSchema)]
pub struct TopUpRequest {
    pub amount: Decimal,
    pub method: String,
    #[serde(default)]
    pub reference: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct TopUpResponse {
    pub available_balance: String,
    pub held_balance: String,
}

#[utoipa::path(
    post,
    path = "/wallets/top-up",
    request_body = TopUpRequest,
    responses(
        (status = 201, description = "Wallet credited", body = TopUpResponse),
        (status = 400, description = "Invalid amount or method"),
        (status = 409, description = "Reference already used"),
    ),
    tag = "wallet"
)]
pub(crate) async fn top_up(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<TopUpRequest>,
) -> AppResult<(StatusCode, Json<TopUpResponse>)> {
    if req.amount <= Decimal::ZERO {
        return Err(AppError::BadRequest(
            "amount must be greater than zero".into(),
        ));
    }
    if !matches!(req.method.as_str(), "SIMULATED_CARD" | "AGENT_CASH") {
        return Err(AppError::BadRequest(format!(
            "unknown top-up method: {}",
            req.method
        )));
    }
    let reference = match req
        .reference
        .as_deref()
        .map(str::trim)
        .filter(|r| !r.is_empty())
    {
        Some(reference) => bounded(reference, "reference", MAX_REFERENCE_CHARS)?,
        None => format!("TOPUP-{}", Uuid::new_v4()),
    };

    let mut tx = state.db.begin().await?;
    let wallet_id: Uuid = sqlx::query_scalar("SELECT id FROM wallets WHERE account_id = $1")
        .bind(auth.account_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| AppError::NotFound("wallet".into()))?;

    let top_up_id: Uuid = sqlx::query_scalar(
        "INSERT INTO top_ups (wallet_id, amount, method, reference)
         VALUES ($1, $2, $3, $4) RETURNING id",
    )
    .bind(wallet_id)
    .bind(req.amount)
    .bind(&req.method)
    .bind(&reference)
    .fetch_one(&mut *tx)
    .await?;

    DbWallet
        .credit_top_up(
            &mut tx,
            auth.account_id,
            req.amount,
            top_up_id,
            &reference,
            &req.method,
        )
        .await?;
    tx.commit().await?;

    let mut conn = state.db.acquire().await?;
    let balance = DbWallet.balance(&mut conn, auth.account_id).await?;

    Ok((
        StatusCode::CREATED,
        Json(TopUpResponse {
            available_balance: money_str(balance.available),
            held_balance: money_str(balance.held),
        }),
    ))
}
