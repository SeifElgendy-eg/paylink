-- Payments, refunds, commissions and the ledger.
-- History = one nullable timestamp per state (no history table, no raw biller payload).
-- ledger_entries and commissions live here because they reference payments / refund_requests.

CREATE TABLE payments (
    id                   UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    customer_account_id  UUID          NOT NULL REFERENCES accounts (id),
    agent_account_id     UUID          REFERENCES accounts (id),
    biller_service_id    UUID          NOT NULL REFERENCES biller_services (id),
    reference            VARCHAR(100)  NOT NULL UNIQUE,
    idempotency_key      VARCHAR(100)  NOT NULL,
    request_hash         CHAR(64)      NOT NULL,
    biller_input_data    JSONB         NOT NULL,
    bill_amount          NUMERIC(12,2) NOT NULL CHECK (bill_amount >= 0),
    service_fee          NUMERIC(12,2) NOT NULL CHECK (service_fee >= 0),
    total_amount         NUMERIC(12,2) NOT NULL CHECK (total_amount >= 0),
    status               VARCHAR(20)   NOT NULL
        CHECK (status IN ('INITIATED', 'FUNDS_HELD', 'SENT_TO_BILLER', 'COMPLETED',
                          'FAILED', 'UNKNOWN', 'REJECTED', 'REFUNDED')),
    failure_reason       TEXT,
    biller_reference     VARCHAR(100)  UNIQUE,
    biller_response_code VARCHAR(30),
    resolved_by          VARCHAR(20)
        CHECK (resolved_by IN ('DIRECT', 'CALLBACK', 'REQUERY', 'RECONCILIATION')),
    retry_count          SMALLINT      NOT NULL DEFAULT 0,
    next_requery_at      TIMESTAMPTZ,
    initiated_at         TIMESTAMPTZ   NOT NULL DEFAULT now(),
    funds_held_at        TIMESTAMPTZ,
    sent_to_biller_at    TIMESTAMPTZ,
    unknown_at           TIMESTAMPTZ,
    completed_at         TIMESTAMPTZ,
    failed_at            TIMESTAMPTZ,
    rejected_at          TIMESTAMPTZ,
    refunded_at          TIMESTAMPTZ,
    updated_at           TIMESTAMPTZ   NOT NULL DEFAULT now(),
    UNIQUE (customer_account_id, idempotency_key),
    CHECK (total_amount = bill_amount + service_fee)
);

-- customer_account_id is covered by the leading column of the two indexes below.
CREATE INDEX payments_customer_initiated_idx ON payments (customer_account_id, initiated_at);
CREATE INDEX payments_status_next_requery_idx ON payments (status, next_requery_at);
CREATE INDEX payments_agent_account_id_idx ON payments (agent_account_id);
CREATE INDEX payments_biller_service_id_idx ON payments (biller_service_id);

CREATE TABLE refund_requests (
    id                      UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    payment_id              UUID          NOT NULL UNIQUE REFERENCES payments (id),
    requested_by_account_id UUID          NOT NULL REFERENCES accounts (id),
    reviewed_by_account_id  UUID          REFERENCES accounts (id),
    reason                  TEXT          NOT NULL,
    approved_amount         NUMERIC(12,2),
    decision_reason         TEXT,
    status                  VARCHAR(20)   NOT NULL
        CHECK (status IN ('PENDING', 'APPROVED', 'REJECTED')),
    requested_at            TIMESTAMPTZ   NOT NULL DEFAULT now(),
    decided_at              TIMESTAMPTZ
);

CREATE INDEX refund_requests_requested_by_idx ON refund_requests (requested_by_account_id);
CREATE INDEX refund_requests_reviewed_by_idx ON refund_requests (reviewed_by_account_id);

CREATE TABLE commissions (
    id               UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    payment_id       UUID          NOT NULL UNIQUE REFERENCES payments (id),
    agent_account_id UUID          NOT NULL REFERENCES accounts (id),
    rate             NUMERIC(5,4)  NOT NULL,
    amount           NUMERIC(12,2) NOT NULL,
    credited_at      TIMESTAMPTZ   NOT NULL DEFAULT now()
);

CREATE INDEX commissions_agent_account_id_idx ON commissions (agent_account_id);

-- Sign rule: amount is always > 0; the direction comes from type.
--   TOP_UP, REFUND, COMMISSION, FEE_INCOME  add to available
--   HOLD                                    moves available -> held
--   RELEASE_HOLD                            moves held -> available
--   FINAL_CHARGE                            removes from held
CREATE TABLE ledger_entries (
    id                UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    wallet_id         UUID          NOT NULL REFERENCES wallets (id),
    payment_id        UUID          REFERENCES payments (id),
    top_up_id         UUID          REFERENCES top_ups (id),
    refund_request_id UUID          REFERENCES refund_requests (id),
    type              VARCHAR(30)   NOT NULL
        CHECK (type IN ('TOP_UP', 'HOLD', 'RELEASE_HOLD', 'FINAL_CHARGE',
                        'REFUND', 'FEE_INCOME', 'COMMISSION')),
    amount            NUMERIC(12,2) NOT NULL CHECK (amount > 0),
    reference         VARCHAR(100)  NOT NULL,
    created_at        TIMESTAMPTZ   NOT NULL DEFAULT now()
);

CREATE INDEX ledger_entries_wallet_id_idx ON ledger_entries (wallet_id);
CREATE INDEX ledger_entries_payment_id_idx ON ledger_entries (payment_id);
CREATE INDEX ledger_entries_top_up_id_idx ON ledger_entries (top_up_id);
CREATE INDEX ledger_entries_refund_request_id_idx ON ledger_entries (refund_request_id);

-- No double charges: each entry type at most once per payment, one ledger row per top-up.
CREATE UNIQUE INDEX ledger_entries_payment_type_uq ON ledger_entries (payment_id, type) WHERE payment_id IS NOT NULL;
CREATE UNIQUE INDEX ledger_entries_top_up_uq ON ledger_entries (top_up_id) WHERE top_up_id IS NOT NULL;
