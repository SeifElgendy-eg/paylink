-- Biller catalog, fee rules, promotions and fraud rules (read at runtime, FR-24).
-- Seed data for these tables is Track 2's own migration.

CREATE TABLE billers (
    id          UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    name        VARCHAR(100) NOT NULL,
    code        VARCHAR(50)  NOT NULL UNIQUE,
    protocol    VARCHAR(30)  NOT NULL,
    adapter_key VARCHAR(50)  NOT NULL,
    is_active   BOOLEAN      NOT NULL DEFAULT true
);

CREATE TABLE biller_services (
    id              UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    biller_id       UUID          NOT NULL REFERENCES billers (id),
    name            VARCHAR(100)  NOT NULL,
    required_fields JSONB         NOT NULL,
    min_amount      NUMERIC(12,2) NOT NULL,
    max_amount      NUMERIC(12,2) NOT NULL,
    is_active       BOOLEAN       NOT NULL DEFAULT true,
    CHECK (min_amount <= max_amount)
);

CREATE INDEX biller_services_biller_id_idx ON biller_services (biller_id);

CREATE TABLE fee_rules (
    id                UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    biller_service_id UUID          NOT NULL UNIQUE REFERENCES biller_services (id),
    fee_type          VARCHAR(20)   NOT NULL
        CHECK (fee_type IN ('FIXED', 'PERCENTAGE', 'TIERED')),
    fixed_amount      NUMERIC(12,2),
    percentage_rate   NUMERIC(5,4),
    min_fee           NUMERIC(12,2),
    tier_threshold    NUMERIC(12,2),
    tier_above_fee    NUMERIC(12,2),
    updated_at        TIMESTAMPTZ   NOT NULL DEFAULT now()
);

CREATE TABLE promotions (
    id         UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    biller_id  UUID        NOT NULL REFERENCES billers (id),
    start_date TIMESTAMPTZ NOT NULL,
    end_date   TIMESTAMPTZ NOT NULL,
    CHECK (end_date > start_date)
);

CREATE INDEX promotions_biller_id_idx ON promotions (biller_id);

CREATE TABLE fraud_rules (
    id                   UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    rule_type            VARCHAR(30)   NOT NULL UNIQUE
        CHECK (rule_type IN ('BLOCKED_ACCOUNT', 'VELOCITY', 'SINGLE_PAYMENT_LIMIT', 'DAILY_LIMIT')),
    chain_order          SMALLINT      NOT NULL UNIQUE,
    is_enabled           BOOLEAN       NOT NULL DEFAULT true,
    min_amount           NUMERIC(12,2),
    max_amount           NUMERIC(12,2),
    basic_daily_limit    NUMERIC(12,2),
    verified_daily_limit NUMERIC(12,2),
    max_count            SMALLINT,
    window_seconds       INT,
    block_minutes        INT,
    updated_at           TIMESTAMPTZ   NOT NULL DEFAULT now()
);
