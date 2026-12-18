# Pattern Note: Adapter + Factory (`BillerAdapter`, `BillerFactory`)

## Problem
PayLink integrates with heterogeneous external billers—ElectroCo v1 (REST/JSON), AquaCo (SOAP/XML), TopUpNet (async REST + webhook callback), and ElectroCo v2 / NetCo—each with different wire formats, error codes, and timeout behaviors. The payment engine must not know or care which protocol a biller speaks.

## Implementation
- **Adapter (`src/biller_integration/mod.rs`)**: `BillerAdapter` exposes a uniform async interface (`inquire`, `pay`, `query_status`) returning normalized `BillQuote` / `BillerResult` / `BillerError` types (including a 10 s timeout mapped to `BillerError::Timeout`).
  - `src/biller_integration/electroco_v1.rs`: REST/JSON adapter.
  - `src/biller_integration/aquaco.rs`: SOAP/XML adapter using `quick-xml`.
  - `src/biller_integration/topupnet.rs`: Async REST adapter (`202 Accepted` → `Pending`) plus `parse_callback`.
- **Factory (`src/biller_integration/mod.rs`)**: `BillerFactory::for_key(adapter_key)` maps the database's `billers.adapter_key` string to `Arc<dyn BillerAdapter>`.

## Benefits
- Adding a new biller (e.g. ElectroCo v2 or NetCo) requires only a new adapter struct and one factory arm—zero changes to `payment_processing`.
- Payment engine tests swap in `FakeBiller` cleanly without mocking HTTP/XML.