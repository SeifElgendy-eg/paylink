//! Audit — OWNER: Track 1 (Person 1)
//! Table: audit_logs (append-only: NO update or delete code, ever)
//! FR-25 / NFR-5: every money movement and admin/support action is audited
//! in the SAME transaction as the change itself.

use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::shared::error::AppResult;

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
pub async fn record(_conn: &mut PgConnection, _entry: AuditEntry) -> AppResult<()> {
    todo!("Track 1: INSERT INTO audit_logs ...")
}
