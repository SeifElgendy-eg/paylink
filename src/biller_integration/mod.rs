//! Biller Integration — OWNER: Track 3 (Person 3); ElectroCo v2 + new-biller
//! test (hard case #8) by Track 4; NetCo adapter by Track 1.
//! FRs: FR-13..FR-15   Patterns: ADAPTER + FACTORY
//!
//! NFR-4: adding a biller or absorbing a biller API change touches ONLY this
//! folder + configuration. Nothing biller-specific may leak outside it.
//! Contracts for the mock billers: docs/contracts/mock-billers.md

pub mod aquaco;
pub mod electroco_v1;
pub mod electroco_v2;
pub mod netco;
pub mod routes;
pub mod topupnet;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Arc;

use crate::shared::money::Money;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BillQuote {
    pub bill_amount: Money,
    pub customer_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaymentRequest {
    /// PayLink's unique payment reference (sent to the biller).
    pub reference: String,
    pub fields: Value,
    pub bill_amount: Money,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum BillerOutcome {
    Success,
    Refused,
    /// Accepted, answer comes later by callback (TopUpNet).
    Pending,
}

/// The ONE shape every adapter translates its biller's reply into.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BillerResult {
    pub payment_reference: String,
    pub biller_reference: Option<String>,
    pub outcome: BillerOutcome,
    pub response_code: Option<String>,
    pub message: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum BillerError {
    /// No answer within 10 s -> payment becomes Unknown.
    #[error("biller timed out")]
    Timeout,
    #[error("biller unreachable: {0}")]
    Unreachable(String),
    #[error("unexpected biller response: {0}")]
    BadResponse(String),
}

#[async_trait]
pub trait BillerAdapter: Send + Sync {
    async fn inquire(&self, fields: &Value) -> Result<BillQuote, BillerError>;
    async fn pay(&self, request: &PaymentRequest) -> Result<BillerResult, BillerError>;
    async fn query_status(&self, payment_reference: &str) -> Result<BillerResult, BillerError>;
}

/// Factory: picks the adapter from billers.adapter_key.
pub struct BillerFactory;

impl BillerFactory {
    pub fn for_key(adapter_key: &str) -> Option<Arc<dyn BillerAdapter>> {
        match adapter_key {
            "electroco_v1" => Some(Arc::new(electroco_v1::ElectroCoV1::from_env())),
            "electroco_v2" => electroco_v2::ElectroCoV2::from_env()
                .map(|adapter| Arc::new(adapter) as Arc<dyn BillerAdapter>),
            "aquaco" => Some(Arc::new(aquaco::AquaCo::from_env())),
            "topupnet" => Some(Arc::new(topupnet::TopUpNet::from_env())),
            "netco" => Some(Arc::new(netco::NetCo::from_env())),
            _ => None,
        }
    }
}
#[cfg(test)]
mod tests {
    use super::BillerFactory;

    #[test]
    fn known_adapter_keys_return_an_adapter() {
        assert!(BillerFactory::for_key("electroco_v1").is_some());
        assert!(BillerFactory::for_key("aquaco").is_some());
        assert!(BillerFactory::for_key("topupnet").is_some());
    }

    #[test]
    fn unknown_adapter_key_returns_none() {
        assert!(BillerFactory::for_key("unknown_biller").is_none());
        assert!(BillerFactory::for_key("").is_none());
    }
}
