//! Accounts & Wallet — OWNER: Track 1 (Person 1)
//! Tables: accounts, wallets, top_ups, ledger_entries
//! FRs: FR-1..FR-5, FR-21   Hard case: #4 (concurrent payments)
//!
//! RULE: balances are NEVER stored — always summed from ledger_entries.
//! RULE: any wallet change locks the wallet row (`SELECT ... FOR UPDATE`).
//!
//! Public contract below is used by Track 2 (commissions, refunds) and
//! Track 3 (payments). Change it only after telling the group.

pub mod routes;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use uuid::{Uuid, uuid};

use crate::shared::error::AppResult;
use crate::shared::money::Money;

/// SYSTEM account seeded by the migrations; fee income and commissions are booked to it.
pub const SYSTEM_ACCOUNT_ID: Uuid = uuid!("00000000-0000-0000-0000-000000000001");
/// The SYSTEM account's "PayLink revenue" wallet.
pub const SYSTEM_WALLET_ID: Uuid = uuid!("00000000-0000-0000-0000-000000000002");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[sqlx(type_name = "VARCHAR", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AccountRole {
    Customer,
    Agent,
    Support,
    Admin,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[sqlx(type_name = "VARCHAR", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum VerificationLevel {
    Basic,
    Verified,
}

/// A ledger amount is always > 0 (enforced by a CHECK); the direction comes from the type:
/// - `TopUp`, `Refund`, `Commission`, `FeeIncome`: add to available
/// - `Hold`: moves available -> held
/// - `ReleaseHold`: moves held -> available
/// - `FinalCharge`: removes from held
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[sqlx(type_name = "VARCHAR", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LedgerEntryType {
    TopUp,
    Hold,
    ReleaseHold,
    FinalCharge,
    Refund,
    FeeIncome,
    Commission,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WalletBalance {
    pub available: Money,
    pub held: Money,
}

/// What other modules may do to a wallet. Every method takes the caller's
/// open transaction (`conn`) so the ledger row and the audit row are written
/// atomically with the caller's own changes (NFR-5).
#[async_trait]
pub trait WalletService: Send + Sync {
    async fn balance(&self, conn: &mut PgConnection, account_id: Uuid) -> AppResult<WalletBalance>;

    /// Lock the wallet and move `amount` from available to held.
    /// Returns `AppError::Rejected` if available < amount (never negative).
    async fn hold(
        &self,
        conn: &mut PgConnection,
        account_id: Uuid,
        amount: Money,
        payment_id: Uuid,
    ) -> AppResult<()>;

    /// Payment failed: give the held amount back to available.
    async fn release_hold(
        &self,
        conn: &mut PgConnection,
        account_id: Uuid,
        amount: Money,
        payment_id: Uuid,
    ) -> AppResult<()>;

    /// Payment completed: turn the hold into a final charge.
    async fn capture(
        &self,
        conn: &mut PgConnection,
        account_id: Uuid,
        amount: Money,
        payment_id: Uuid,
    ) -> AppResult<()>;

    /// Add money: TOP_UP, REFUND (post-completion), COMMISSION, FEE_INCOME.
    async fn credit(
        &self,
        conn: &mut PgConnection,
        account_id: Uuid,
        amount: Money,
        entry_type: LedgerEntryType,
        reference: &str,
    ) -> AppResult<()>;
}
