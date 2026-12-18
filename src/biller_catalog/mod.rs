//! Biller Catalog — OWNER: Track 2 (Person 2)
//! Tables: billers, biller_services
//! FRs: FR-6, FR-7

pub mod routes;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::PgPool;
use uuid::Uuid;

use crate::audit::{self, ActorType, AuditEntry};
use crate::shared::error::{AppError, AppResult};
use crate::shared::money::Money;

/// Everything Payment Processing needs to know about a service it pays.
#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct BillerServiceInfo {
    pub service_id: Uuid,
    pub biller_id: Uuid,
    pub biller_code: String,
    /// Picks the adapter in BillerFactory, e.g. "electroco_v1", "electroco_v2".
    pub adapter_key: String,
    pub name: String,
    pub required_fields: Value,
    pub min_amount: Money,
    pub max_amount: Money,
    pub is_active: bool,
}

pub async fn find_service(db: &PgPool, service_id: Uuid) -> AppResult<Option<BillerServiceInfo>> {
    let info = sqlx::query_as(
        "SELECT s.id AS service_id, b.id AS biller_id, b.code AS biller_code, b.adapter_key,
                s.name, s.required_fields, s.min_amount, s.max_amount,
                (s.is_active AND b.is_active) AS is_active
         FROM biller_services s
         JOIN billers b ON b.id = s.biller_id
         WHERE s.id = $1",
    )
    .bind(service_id)
    .fetch_optional(db)
    .await?;
    Ok(info)
}

/// `GET /billers` row: an active biller and its active services (FR-7).
#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct BillerListing {
    pub id: Uuid,
    pub name: String,
    pub code: String,
    pub services: Vec<ServiceListing>,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ServiceListing {
    pub id: Uuid,
    pub name: String,
    #[schema(value_type = Object)]
    pub required_fields: Value,
    #[schema(value_type = String)]
    pub min_amount: Money,
    #[schema(value_type = String)]
    pub max_amount: Money,
}

/// Active billers with their active services, by name.
pub async fn list_billers(db: &PgPool) -> AppResult<Vec<BillerListing>> {
    let rows: Vec<ListingRow> = sqlx::query_as(
        "SELECT b.id AS biller_id, b.name AS biller_name, b.code, s.id, s.name,
                s.required_fields, s.min_amount, s.max_amount
         FROM billers b
         JOIN biller_services s ON s.biller_id = b.id
         WHERE b.is_active AND s.is_active
         ORDER BY b.code, s.name",
    )
    .fetch_all(db)
    .await?;

    let mut billers: Vec<BillerListing> = Vec::new();
    for row in rows {
        let service = ServiceListing {
            id: row.id,
            name: row.name,
            required_fields: row.required_fields,
            min_amount: row.min_amount,
            max_amount: row.max_amount,
        };
        match billers.last_mut() {
            Some(last) if last.id == row.biller_id => last.services.push(service),
            _ => billers.push(BillerListing {
                id: row.biller_id,
                name: row.biller_name,
                code: row.code,
                services: vec![service],
            }),
        }
    }
    Ok(billers)
}

#[derive(sqlx::FromRow)]
struct ListingRow {
    biller_id: Uuid,
    biller_name: String,
    code: String,
    id: Uuid,
    name: String,
    required_fields: Value,
    min_amount: Money,
    max_amount: Money,
}

/// One `billers` row, as admins see it (FR-6).
#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct Biller {
    pub id: Uuid,
    pub name: String,
    pub code: String,
    pub protocol: String,
    pub adapter_key: String,
    pub is_active: bool,
}

#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
pub struct NewBiller {
    pub name: String,
    pub code: String,
    pub protocol: String,
    /// Picks the adapter in BillerFactory, e.g. "electroco_v1".
    pub adapter_key: String,
}

/// Fields left out keep their current value.
#[derive(Debug, Clone, Default, Deserialize, utoipa::ToSchema)]
pub struct BillerUpdate {
    pub name: Option<String>,
    pub adapter_key: Option<String>,
    pub is_active: Option<bool>,
}

/// One `biller_services` row, as admins see it (FR-6).
#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct BillerService {
    pub id: Uuid,
    pub biller_id: Uuid,
    pub name: String,
    #[schema(value_type = Object)]
    pub required_fields: Value,
    #[schema(value_type = String)]
    pub min_amount: Money,
    #[schema(value_type = String)]
    pub max_amount: Money,
    pub is_active: bool,
}

#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
pub struct NewService {
    pub biller_id: Uuid,
    pub name: String,
    /// JSON array of field names the customer must fill, e.g. `["meter_number"]`.
    #[schema(value_type = Object)]
    pub required_fields: Value,
    #[schema(value_type = String)]
    pub min_amount: Money,
    #[schema(value_type = String)]
    pub max_amount: Money,
}

/// Fields left out keep their current value.
#[derive(Debug, Clone, Default, Deserialize, utoipa::ToSchema)]
pub struct ServiceUpdate {
    pub name: Option<String>,
    #[schema(value_type = Option<String>)]
    pub min_amount: Option<Money>,
    #[schema(value_type = Option<String>)]
    pub max_amount: Option<Money>,
    pub is_active: Option<bool>,
}

const BILLER_COLUMNS: &str = "id, name, code, protocol, adapter_key, is_active";
const SERVICE_COLUMNS: &str =
    "id, biller_id, name, required_fields, min_amount, max_amount, is_active";

fn not_blank(value: &str, field: &str) -> AppResult<()> {
    if value.trim().is_empty() {
        return Err(AppError::BadRequest(format!("{field} must not be empty")));
    }
    Ok(())
}

fn admin_audit(
    admin: Uuid,
    action: &str,
    entity_type: &str,
    entity_id: Uuid,
    reason: String,
) -> AuditEntry {
    AuditEntry {
        actor_account_id: Some(admin),
        actor_type: ActorType::User,
        action: action.into(),
        entity_type: entity_type.into(),
        entity_id,
        reason,
    }
}

/// FR-6: add a biller. Audited in the same transaction.
pub async fn create_biller(db: &PgPool, admin: Uuid, input: NewBiller) -> AppResult<Biller> {
    for (value, field) in [
        (&input.name, "name"),
        (&input.code, "code"),
        (&input.protocol, "protocol"),
        (&input.adapter_key, "adapter_key"),
    ] {
        not_blank(value, field)?;
    }
    let mut tx = db.begin().await?;
    let biller: Biller = sqlx::query_as(&format!(
        "INSERT INTO billers (name, code, protocol, adapter_key)
         VALUES ($1, $2, $3, $4) RETURNING {BILLER_COLUMNS}"
    ))
    .bind(input.name.trim())
    .bind(input.code.trim())
    .bind(input.protocol.trim())
    .bind(input.adapter_key.trim())
    .fetch_one(&mut *tx)
    .await?;
    let reason = format!("admin added biller {}", biller.code);
    audit::record(
        &mut tx,
        admin_audit(admin, "BILLER_CREATED", "BILLER", biller.id, reason),
    )
    .await?;
    tx.commit().await?;
    Ok(biller)
}

/// FR-6: edit or disable a biller. A disabled biller disappears from `GET /billers`.
pub async fn update_biller(
    db: &PgPool,
    admin: Uuid,
    biller_id: Uuid,
    changes: BillerUpdate,
) -> AppResult<Biller> {
    if let Some(name) = &changes.name {
        not_blank(name, "name")?;
    }
    if let Some(key) = &changes.adapter_key {
        not_blank(key, "adapter_key")?;
    }
    let mut tx = db.begin().await?;
    let biller: Biller = sqlx::query_as(&format!(
        "UPDATE billers SET name = COALESCE($2, name),
                            adapter_key = COALESCE($3, adapter_key),
                            is_active = COALESCE($4, is_active)
         WHERE id = $1 RETURNING {BILLER_COLUMNS}"
    ))
    .bind(biller_id)
    .bind(changes.name.as_deref().map(str::trim))
    .bind(changes.adapter_key.as_deref().map(str::trim))
    .bind(changes.is_active)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| AppError::NotFound(format!("biller {biller_id}")))?;
    let reason = format!(
        "admin edited biller {} (active: {})",
        biller.code, biller.is_active
    );
    audit::record(
        &mut tx,
        admin_audit(admin, "BILLER_UPDATED", "BILLER", biller.id, reason),
    )
    .await?;
    tx.commit().await?;
    Ok(biller)
}

fn check_required_fields(fields: &Value) -> AppResult<()> {
    let ok = fields
        .as_array()
        .is_some_and(|items| items.iter().all(|item| item.is_string()));
    if !ok {
        return Err(AppError::BadRequest(
            "required_fields must be a list of field names".into(),
        ));
    }
    Ok(())
}

fn check_amounts(min: Money, max: Money) -> AppResult<()> {
    if min <= Money::ZERO || min > max {
        return Err(AppError::BadRequest(
            "min_amount must be above 0 and not above max_amount".into(),
        ));
    }
    Ok(())
}

/// FR-6: add a service to an existing biller. Audited in the same transaction.
pub async fn create_service(
    db: &PgPool,
    admin: Uuid,
    input: NewService,
) -> AppResult<BillerService> {
    not_blank(&input.name, "name")?;
    check_required_fields(&input.required_fields)?;
    check_amounts(input.min_amount, input.max_amount)?;
    let mut tx = db.begin().await?;
    let biller_exists: Option<Uuid> = sqlx::query_scalar("SELECT id FROM billers WHERE id = $1")
        .bind(input.biller_id)
        .fetch_optional(&mut *tx)
        .await?;
    if biller_exists.is_none() {
        return Err(AppError::NotFound(format!("biller {}", input.biller_id)));
    }
    let service: BillerService = sqlx::query_as(&format!(
        "INSERT INTO biller_services (biller_id, name, required_fields, min_amount, max_amount)
         VALUES ($1, $2, $3, $4, $5) RETURNING {SERVICE_COLUMNS}"
    ))
    .bind(input.biller_id)
    .bind(input.name.trim())
    .bind(&input.required_fields)
    .bind(input.min_amount)
    .bind(input.max_amount)
    .fetch_one(&mut *tx)
    .await?;
    let reason = format!("admin added service {}", service.name);
    audit::record(
        &mut tx,
        admin_audit(
            admin,
            "SERVICE_CREATED",
            "BILLER_SERVICE",
            service.id,
            reason,
        ),
    )
    .await?;
    tx.commit().await?;
    Ok(service)
}

/// FR-6: edit or disable a service. min above max is refused (400) by the
/// database CHECK, so nothing changes.
pub async fn update_service(
    db: &PgPool,
    admin: Uuid,
    service_id: Uuid,
    changes: ServiceUpdate,
) -> AppResult<BillerService> {
    if let Some(name) = &changes.name {
        not_blank(name, "name")?;
    }
    if changes.min_amount.is_some_and(|min| min <= Money::ZERO) {
        return Err(AppError::BadRequest("min_amount must be above 0".into()));
    }
    let mut tx = db.begin().await?;
    let service: BillerService = sqlx::query_as(&format!(
        "UPDATE biller_services SET name = COALESCE($2, name),
                                    min_amount = COALESCE($3, min_amount),
                                    max_amount = COALESCE($4, max_amount),
                                    is_active = COALESCE($5, is_active)
         WHERE id = $1 RETURNING {SERVICE_COLUMNS}"
    ))
    .bind(service_id)
    .bind(changes.name.as_deref().map(str::trim))
    .bind(changes.min_amount)
    .bind(changes.max_amount)
    .bind(changes.is_active)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| AppError::NotFound(format!("biller service {service_id}")))?;
    let reason = format!(
        "admin edited service {} (active: {})",
        service.name, service.is_active
    );
    audit::record(
        &mut tx,
        admin_audit(
            admin,
            "SERVICE_UPDATED",
            "BILLER_SERVICE",
            service.id,
            reason,
        ),
    )
    .await?;
    tx.commit().await?;
    Ok(service)
}

/// Demo catalog (`seed/demo_catalog.sql`): ElectroCo, AquaCo, TopUpNet,
/// NetCo with their services and fee rules. Safe to run on every start.
/// Not a migration, so tests that create their own billers don't clash.
pub async fn seed_demo(db: &PgPool) -> AppResult<()> {
    sqlx::raw_sql(include_str!("../../seed/demo_catalog.sql"))
        .execute(db)
        .await?;
    Ok(())
}
