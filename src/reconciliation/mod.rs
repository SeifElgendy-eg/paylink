//! Reconciliation — OWNER: Track 4 (Person 4)
//! Tables: reconciliation_reports, reconciliation_discrepancies
//! FR: FR-26   Pattern: OBSERVER   Hard case: #7
//! Resolves Unknown payments only through Payment Processing's public API
//! (never writes payments.status directly).

pub mod routes;
