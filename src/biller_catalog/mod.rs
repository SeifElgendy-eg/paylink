//! Biller Catalog — OWNER: Track 2 (Person 2)
//! Tables: billers, biller_services
//! FRs: FR-6, FR-7

pub mod routes;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::PgPool;
use uuid::Uuid;

use crate::shared::error::AppResult;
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

/// Demo catalog (`seed/demo_catalog.sql`): ElectroCo, AquaCo, TopUpNet,
/// NetCo with their services and fee rules. Safe to run on every start.
/// Not a migration, so tests that create their own billers don't clash.
pub async fn seed_demo(db: &PgPool) -> AppResult<()> {
    sqlx::raw_sql(include_str!("../../seed/demo_catalog.sql"))
        .execute(db)
        .await?;
    Ok(())
}
