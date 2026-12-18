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
#[derive(Debug, Clone, Serialize, Deserialize)]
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

pub async fn find_service(_db: &PgPool, _service_id: Uuid) -> AppResult<Option<BillerServiceInfo>> {
    todo!("Track 2: join biller_services + billers")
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
pub async fn list_billers(_db: &PgPool) -> AppResult<Vec<BillerListing>> {
    todo!()
}

/// Demo catalog (`seed/demo_catalog.sql`): ElectroCo, AquaCo, TopUpNet,
/// NetCo with their services and fee rules. Safe to run on every start.
/// Not a migration, so tests that create their own billers don't clash.
pub async fn seed_demo(_db: &PgPool) -> AppResult<()> {
    todo!()
}
