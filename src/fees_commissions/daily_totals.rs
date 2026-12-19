//! FR-28: per-biller totals for one Cairo day. Reads `payments` (Track 3's
//! table) read-only. Only Completed payments add to the bill, fee and
//! commission totals; a payment that reached Failed (also Failed -> Refunded)
//! counts as a failure. A payment belongs to the Cairo day it was initiated in.

use chrono::NaiveDate;
use serde::Serialize;
use sqlx::PgPool;
use uuid::Uuid;

use crate::payment_processing::PaymentStatus;
use crate::shared::clock::cairo_day_bounds;
use crate::shared::error::AppResult;
use crate::shared::money::Money;

#[derive(Debug, Clone, PartialEq, Serialize, utoipa::ToSchema)]
pub struct DailyTotals {
    pub date: NaiveDate,
    /// Every active biller (zeros when it had no payments), plus any inactive
    /// biller that still had payments that day.
    pub billers: Vec<BillerDailyTotals>,
}

#[derive(Debug, Clone, PartialEq, Serialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct BillerDailyTotals {
    pub biller_id: Uuid,
    pub biller_code: String,
    pub biller_name: String,
    pub payment_count: i64,
    pub completed_count: i64,
    pub failed_count: i64,
    #[schema(value_type = String)]
    pub total_bill_amount: Money,
    #[schema(value_type = String)]
    pub total_fees: Money,
    #[schema(value_type = String)]
    pub total_commissions: Money,
}

pub async fn daily_totals(db: &PgPool, date: NaiveDate) -> AppResult<DailyTotals> {
    // Noon UTC is always inside the same Cairo date.
    let noon = date.and_hms_opt(12, 0, 0).expect("valid time").and_utc();
    let (start, end) = cairo_day_bounds(noon);
    let mut billers: Vec<BillerDailyTotals> = sqlx::query_as(
        "SELECT b.id AS biller_id, b.code AS biller_code, b.name AS biller_name,
                COUNT(p.id) AS payment_count,
                COUNT(p.id) FILTER (WHERE p.status = $3) AS completed_count,
                COUNT(p.id) FILTER (WHERE p.failed_at IS NOT NULL) AS failed_count,
                COALESCE(SUM(p.bill_amount) FILTER (WHERE p.status = $3), 0)::NUMERIC(12, 2) AS total_bill_amount,
                COALESCE(SUM(p.service_fee) FILTER (WHERE p.status = $3), 0)::NUMERIC(12, 2) AS total_fees,
                COALESCE(SUM(c.amount) FILTER (WHERE p.status = $3), 0)::NUMERIC(12, 2) AS total_commissions
         FROM billers b
         LEFT JOIN biller_services s ON s.biller_id = b.id
         LEFT JOIN payments p ON p.biller_service_id = s.id
                             AND p.initiated_at >= $1 AND p.initiated_at < $2
         LEFT JOIN commissions c ON c.payment_id = p.id
         GROUP BY b.id
         HAVING b.is_active OR COUNT(p.id) > 0
         ORDER BY b.code",
    )
    .bind(start)
    .bind(end)
    .bind(PaymentStatus::Completed)
    .fetch_all(db)
    .await?;
    // A zero comes back from Postgres without its 2 decimals; show "0.00".
    for biller in &mut billers {
        biller.total_bill_amount.rescale(2);
        biller.total_fees.rescale(2);
        biller.total_commissions.rescale(2);
    }
    Ok(DailyTotals { date, billers })
}
