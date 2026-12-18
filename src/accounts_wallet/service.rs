//! Real `WalletService`: ledger rows + wallet row locks. OWNER: Track 1.
//!
//! Every mutating method locks the wallet row (`SELECT … FOR UPDATE`) and
//! inserts exactly one ledger entry, so concurrent holds cannot go negative.

use async_trait::async_trait;
use rust_decimal::Decimal;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::accounts_wallet::{LedgerEntryType, WalletBalance, WalletService};
use crate::audit::{ActorType, AuditEntry, record};
use crate::shared::error::{AppError, AppResult};
use crate::shared::money::Money;

#[derive(Debug, Default, Clone, Copy)]
pub struct DbWallet;

impl DbWallet {
    /// Find the account's wallet, locking it until the caller's transaction ends.
    async fn lock_wallet(conn: &mut PgConnection, account_id: Uuid) -> AppResult<Uuid> {
        sqlx::query_scalar("SELECT id FROM wallets WHERE account_id = $1 FOR UPDATE")
            .bind(account_id)
            .fetch_optional(&mut *conn)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("wallet for account {account_id}")))
    }

    /// Read the wallet without locking it (read-only callers).
    async fn find_wallet(conn: &mut PgConnection, account_id: Uuid) -> AppResult<Uuid> {
        sqlx::query_scalar("SELECT id FROM wallets WHERE account_id = $1")
            .bind(account_id)
            .fetch_optional(&mut *conn)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("wallet for account {account_id}")))
    }

    /// Sum the ledger. Balances are never stored (hard rule 2).
    async fn balance_of(conn: &mut PgConnection, wallet_id: Uuid) -> AppResult<WalletBalance> {
        let (available, held): (Decimal, Decimal) = sqlx::query_as(
            "SELECT
                 COALESCE(SUM(CASE
                     WHEN type IN ('TOP_UP', 'REFUND', 'COMMISSION', 'FEE_INCOME', 'RELEASE_HOLD')
                         THEN amount
                     WHEN type = 'HOLD' THEN -amount
                     ELSE 0 END), 0) AS available,
                 COALESCE(SUM(CASE
                     WHEN type = 'HOLD' THEN amount
                     WHEN type IN ('RELEASE_HOLD', 'FINAL_CHARGE') THEN -amount
                     ELSE 0 END), 0) AS held
             FROM ledger_entries
             WHERE wallet_id = $1",
        )
        .bind(wallet_id)
        .fetch_one(&mut *conn)
        .await?;
        Ok(WalletBalance { available, held })
    }

    #[allow(clippy::too_many_arguments)]
    async fn insert_entry(
        conn: &mut PgConnection,
        wallet_id: Uuid,
        payment_id: Option<Uuid>,
        top_up_id: Option<Uuid>,
        refund_request_id: Option<Uuid>,
        entry_type: LedgerEntryType,
        amount: Money,
        reference: &str,
    ) -> AppResult<()> {
        sqlx::query(
            "INSERT INTO ledger_entries
                 (wallet_id, payment_id, top_up_id, refund_request_id, type, amount, reference)
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(wallet_id)
        .bind(payment_id)
        .bind(top_up_id)
        .bind(refund_request_id)
        .bind(entry_type)
        .bind(amount)
        .bind(reference)
        .execute(&mut *conn)
        .await?;
        Ok(())
    }

    /// Sum what this specific payment currently holds in this wallet.
    async fn payment_held(
        conn: &mut PgConnection,
        wallet_id: Uuid,
        payment_id: Uuid,
    ) -> AppResult<Decimal> {
        let held: Decimal = sqlx::query_scalar(
            "SELECT COALESCE(SUM(CASE
                 WHEN type = 'HOLD' THEN amount
                 WHEN type IN ('RELEASE_HOLD', 'FINAL_CHARGE') THEN -amount
                 ELSE 0 END), 0)
             FROM ledger_entries
             WHERE wallet_id = $1 AND payment_id = $2",
        )
        .bind(wallet_id)
        .bind(payment_id)
        .fetch_one(&mut *conn)
        .await?;
        Ok(held)
    }

    /// Record the audit row for a ledger entry in the caller's transaction (FR-25).
    async fn audit_ledger_entry(
        conn: &mut PgConnection,
        actor_account_id: Option<Uuid>,
        actor_type: ActorType,
        action: &str,
        entity_type: &str,
        entity_id: Uuid,
        reason: String,
    ) -> AppResult<()> {
        record(
            conn,
            AuditEntry {
                actor_account_id,
                actor_type,
                action: action.to_string(),
                entity_type: entity_type.to_string(),
                entity_id,
                reason,
            },
        )
        .await
    }
}

fn entry_type_action(entry_type: LedgerEntryType) -> &'static str {
    match entry_type {
        LedgerEntryType::TopUp => "TOP_UP",
        LedgerEntryType::Hold => "HOLD",
        LedgerEntryType::ReleaseHold => "RELEASE_HOLD",
        LedgerEntryType::FinalCharge => "FINAL_CHARGE",
        LedgerEntryType::Refund => "REFUND",
        LedgerEntryType::FeeIncome => "FEE_INCOME",
        LedgerEntryType::Commission => "COMMISSION",
    }
}

fn check_positive(amount: Money) -> AppResult<()> {
    if amount <= Decimal::ZERO {
        return Err(AppError::BadRequest(
            "amount must be greater than zero".into(),
        ));
    }
    Ok(())
}

#[async_trait]
impl WalletService for DbWallet {
    async fn balance(&self, conn: &mut PgConnection, account_id: Uuid) -> AppResult<WalletBalance> {
        let wallet_id = Self::find_wallet(conn, account_id).await?;
        Self::balance_of(conn, wallet_id).await
    }

    async fn hold(
        &self,
        conn: &mut PgConnection,
        account_id: Uuid,
        amount: Money,
        payment_id: Uuid,
    ) -> AppResult<()> {
        check_positive(amount)?;
        let wallet_id = Self::lock_wallet(conn, account_id).await?;
        let balance = Self::balance_of(conn, wallet_id).await?;
        if balance.available < amount {
            return Err(AppError::Rejected(format!(
                "insufficient funds: available {}, needed {amount}",
                balance.available
            )));
        }
        let reference = format!("PAYMENT-{payment_id}");
        Self::insert_entry(
            conn,
            wallet_id,
            Some(payment_id),
            None,
            None,
            LedgerEntryType::Hold,
            amount,
            &reference,
        )
        .await?;
        Self::audit_ledger_entry(
            conn,
            None,
            ActorType::System,
            "HOLD",
            "PAYMENT",
            payment_id,
            format!("hold {amount:.2} reference={reference}"),
        )
        .await
    }

    async fn release_hold(
        &self,
        conn: &mut PgConnection,
        account_id: Uuid,
        amount: Money,
        payment_id: Uuid,
    ) -> AppResult<()> {
        check_positive(amount)?;
        let wallet_id = Self::lock_wallet(conn, account_id).await?;
        let balance = Self::balance_of(conn, wallet_id).await?;
        let payment_held = Self::payment_held(conn, wallet_id, payment_id).await?;
        if payment_held != amount {
            return Err(AppError::Rejected(format!(
                "payment {payment_id} holds {payment_held}, cannot release {amount}"
            )));
        }
        if balance.held < amount {
            return Err(AppError::Rejected(format!(
                "cannot release {}: only {} is held",
                amount, balance.held
            )));
        }
        let reference = format!("PAYMENT-{payment_id}");
        Self::insert_entry(
            conn,
            wallet_id,
            Some(payment_id),
            None,
            None,
            LedgerEntryType::ReleaseHold,
            amount,
            &reference,
        )
        .await?;
        Self::audit_ledger_entry(
            conn,
            None,
            ActorType::System,
            "RELEASE_HOLD",
            "PAYMENT",
            payment_id,
            format!("release hold {amount:.2} reference={reference}"),
        )
        .await
    }

    async fn capture(
        &self,
        conn: &mut PgConnection,
        account_id: Uuid,
        amount: Money,
        payment_id: Uuid,
    ) -> AppResult<()> {
        check_positive(amount)?;
        let wallet_id = Self::lock_wallet(conn, account_id).await?;
        let balance = Self::balance_of(conn, wallet_id).await?;
        let payment_held = Self::payment_held(conn, wallet_id, payment_id).await?;
        if payment_held != amount {
            return Err(AppError::Rejected(format!(
                "payment {payment_id} holds {payment_held}, cannot charge {amount}"
            )));
        }
        if balance.held < amount {
            return Err(AppError::Rejected(format!(
                "cannot charge {}: only {} is held",
                amount, balance.held
            )));
        }
        let reference = format!("PAYMENT-{payment_id}");
        Self::insert_entry(
            conn,
            wallet_id,
            Some(payment_id),
            None,
            None,
            LedgerEntryType::FinalCharge,
            amount,
            &reference,
        )
        .await?;
        Self::audit_ledger_entry(
            conn,
            None,
            ActorType::System,
            "FINAL_CHARGE",
            "PAYMENT",
            payment_id,
            format!("final charge {amount:.2} reference={reference}"),
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn credit(
        &self,
        conn: &mut PgConnection,
        account_id: Uuid,
        amount: Money,
        entry_type: LedgerEntryType,
        reference: &str,
        payment_id: Option<Uuid>,
        refund_request_id: Option<Uuid>,
    ) -> AppResult<()> {
        check_positive(amount)?;
        if !matches!(
            entry_type,
            LedgerEntryType::Refund | LedgerEntryType::Commission | LedgerEntryType::FeeIncome
        ) {
            return Err(AppError::BadRequest(format!(
                "credit only accepts REFUND, COMMISSION, FEE_INCOME (got {})",
                entry_type_action(entry_type)
            )));
        }
        let Some(payment_id) = payment_id else {
            return Err(AppError::BadRequest("credit requires a payment_id".into()));
        };
        if entry_type == LedgerEntryType::Refund && refund_request_id.is_none() {
            return Err(AppError::BadRequest(
                "REFUND credit requires a refund_request_id".into(),
            ));
        }

        let wallet_id = Self::lock_wallet(conn, account_id).await?;
        Self::insert_entry(
            conn,
            wallet_id,
            Some(payment_id),
            None,
            refund_request_id,
            entry_type,
            amount,
            reference,
        )
        .await?;

        let action = entry_type_action(entry_type);
        let (entity_type, entity_id, link) = match refund_request_id {
            Some(refund_id) => (
                "REFUND_REQUEST",
                refund_id,
                format!("payment={payment_id} refund_request={refund_id}"),
            ),
            None => ("PAYMENT", payment_id, format!("payment={payment_id}")),
        };
        Self::audit_ledger_entry(
            conn,
            None,
            ActorType::System,
            action,
            entity_type,
            entity_id,
            format!("{action} {amount:.2} reference={reference} {link}"),
        )
        .await
    }
}

impl DbWallet {
    /// Top-up path: the ledger row carries `top_up_id`, so the database's
    /// one-entry-per-top-up index protects against double credit.
    pub async fn credit_top_up(
        &self,
        conn: &mut PgConnection,
        account_id: Uuid,
        amount: Money,
        top_up_id: Uuid,
        reference: &str,
        method: &str,
    ) -> AppResult<()> {
        check_positive(amount)?;
        let wallet_id = Self::lock_wallet(conn, account_id).await?;
        Self::insert_entry(
            conn,
            wallet_id,
            None,
            Some(top_up_id),
            None,
            LedgerEntryType::TopUp,
            amount,
            reference,
        )
        .await?;
        Self::audit_ledger_entry(
            conn,
            Some(account_id),
            ActorType::User,
            "TOP_UP",
            "TOP_UP",
            top_up_id,
            format!("top-up via {method}: {amount:.2} reference={reference}"),
        )
        .await
    }
}
