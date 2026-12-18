//! Audit — OWNER: Track 1 (Person 1)
//! Table: audit_logs (append-only: NO update or delete code, ever)
//! FR-25 / NFR-5: every money movement and admin/support action is audited
//! in the SAME transaction as the change itself.

use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::shared::error::{AppError, AppResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[sqlx(type_name = "VARCHAR", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ActorType {
    User,
    System,
    Biller,
}

/// Who, what, why. `actor_account_id` is None for SYSTEM / BILLER actions.
#[derive(Debug, Clone)]
pub struct AuditEntry {
    pub actor_account_id: Option<Uuid>,
    pub actor_type: ActorType,
    pub action: String,
    pub entity_type: String,
    pub entity_id: Uuid,
    pub reason: String,
}

/// Write one audit row inside the caller's transaction.
pub async fn record(conn: &mut PgConnection, entry: AuditEntry) -> AppResult<()> {
    // The database CHECK enforces this too; fail clearly before touching the DB.
    let actor_account_id = match entry.actor_type {
        ActorType::User => Some(entry.actor_account_id.ok_or_else(|| {
            AppError::BadRequest("USER audit entries need an actor_account_id".into())
        })?),
        ActorType::System | ActorType::Biller => None,
    };

    sqlx::query(
        "INSERT INTO audit_logs
             (actor_account_id, actor_type, action, entity_type, entity_id, reason)
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(actor_account_id)
    .bind(entry.actor_type)
    .bind(&entry.action)
    .bind(&entry.entity_type)
    .bind(entry.entity_id)
    .bind(&entry.reason)
    .execute(conn)
    .await?;

    Ok(())
}
