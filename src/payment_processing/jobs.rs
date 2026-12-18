//! Background jobs for Payment Processing — OWNER: Track 3.
//! FR-13: `main.rs` calls [`run_requery_pass`] every 30 seconds.

use std::sync::Arc;
use std::time::Duration;

use sqlx::PgPool;

use crate::accounts_wallet::service::DbWallet;
use crate::biller_catalog::find_service;
use crate::biller_integration::BillerFactory;
use crate::fees_commissions::DbFeeService;
use crate::fraud_checks::FraudRuleChain;
use crate::payment_processing::service::{
    self, PaymentDeps, PaymentRecord, requery_due_payments_for_service,
};
use crate::shared::clock::{Clock, SystemClock};
use crate::shared::error::AppResult;
use crate::shared::events::EventPublisher;

/// How often the app re-queries billers about `Unknown` payments.
pub const REQUERY_INTERVAL: Duration = Duration::from_secs(30);

/// One re-query pass over every `Unknown` payment that is due, each asked of
/// its own biller (the adapter comes from its service's `adapter_key`, NFR-4).
/// A service whose adapter can't be built, or whose re-query fails, is logged
/// and skipped, so one broken biller never stops the others.
pub async fn run_requery_pass(
    db: &PgPool,
    events: &dyn EventPublisher,
    clock: Arc<dyn Clock>,
) -> AppResult<Vec<PaymentRecord>> {
    let service_ids = service::services_with_due_requeries(db, clock.now()).await?;
    if service_ids.is_empty() {
        return Ok(Vec::new());
    }
    let fees = DbFeeService::new(clock.clone());
    let fraud = FraudRuleChain::load(db).await?;

    let mut resolved = Vec::new();
    for service_id in service_ids {
        // Inactive services are included: their payments still need an answer.
        let Some(biller_service) = find_service(db, service_id).await? else {
            tracing::warn!(%service_id, "re-query: biller service not found");
            continue;
        };
        let Some(biller) = BillerFactory::for_key(&biller_service.adapter_key) else {
            tracing::warn!(adapter_key = %biller_service.adapter_key, "re-query: no adapter");
            continue;
        };
        let deps = PaymentDeps {
            wallet: &DbWallet,
            fees: &fees,
            fraud: &fraud,
            biller: biller.as_ref(),
            events,
            clock: clock.as_ref(),
        };
        match requery_due_payments_for_service(db, service_id, &deps).await {
            Ok(records) => resolved.extend(records),
            Err(error) => tracing::error!(%service_id, %error, "re-query failed"),
        }
    }
    Ok(resolved)
}

/// Runs [`run_requery_pass`] forever on the real clock. Errors are logged and
/// the loop keeps going; it never takes the app down.
pub async fn requery_loop(db: PgPool, events: Arc<dyn EventPublisher>) {
    let mut ticker = tokio::time::interval(REQUERY_INTERVAL);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        ticker.tick().await;
        match run_requery_pass(&db, events.as_ref(), Arc::new(SystemClock)).await {
            Ok(records) if !records.is_empty() => {
                tracing::info!(count = records.len(), "re-query pass updated payments")
            }
            Ok(_) => {}
            Err(error) => tracing::error!(%error, "re-query pass failed"),
        }
    }
}
