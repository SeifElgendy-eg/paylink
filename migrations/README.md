# Migrations

SQLx migrations (`sqlx migrate add <name>` creates a new file here). `#[sqlx::test]`
runs every file in this folder on a fresh database for each test.

**Step 0:** whoever built the database pushes the finished migration files here.

Then compare them with `docs/design/entity_relationship_diagram.puml`. If any of
these are missing, add them in **one new** migration (never edit an old one):

- `accounts.password_hash`
- `fraud_rules` table
- `payments`: `request_hash`, `biller_reference` (unique), `biller_response_code`,
  `resolved_by`, `next_requery_at`, one `*_at` timestamp per state
  (`initiated_at`, `funds_held_at`, `sent_to_biller_at`, `unknown_at`,
  `completed_at`, `failed_at`, `rejected_at`, `refunded_at`);
  idempotency key unique per `(customer_account_id, idempotency_key)`
- `audit_logs.actor_type` and `actor_account_id` nullable
- `notifications.next_retry_at`
- `billers.adapter_key`
- `refund_requests.approved_amount`, `decision_reason`
- `ledger_entries.refund_request_id`
- `reconciliation_reports.source_file`; `reconciliation_discrepancies.resolved_by_account_id`, `resolved_at`
- Seed: one SYSTEM account + PayLink revenue wallet

After this, schema changes need the whole group (see `AGENTS.md` §3).
