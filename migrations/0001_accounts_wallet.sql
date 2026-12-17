-- Accounts & wallet. Balances are NOT stored: they are summed from ledger_entries.

CREATE TABLE accounts (
    id                 UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    full_name          VARCHAR(150) NOT NULL,
    phone_number       VARCHAR(20)  NOT NULL UNIQUE,
    email              VARCHAR(150) NOT NULL UNIQUE,
    password_hash      VARCHAR(255) NOT NULL,
    role               VARCHAR(20)  NOT NULL
        CHECK (role IN ('CUSTOMER', 'AGENT', 'SUPPORT', 'ADMIN')),
    verification_level VARCHAR(20)  NOT NULL
        CHECK (verification_level IN ('BASIC', 'VERIFIED')),
    is_blocked         BOOLEAN      NOT NULL DEFAULT false,
    blocked_until      TIMESTAMPTZ,
    created_at         TIMESTAMPTZ  NOT NULL DEFAULT now()
);

CREATE TABLE wallets (
    id         UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    account_id UUID        NOT NULL UNIQUE REFERENCES accounts (id),
    currency   CHAR(3)     NOT NULL DEFAULT 'EGP',
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE top_ups (
    id               UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    wallet_id        UUID          NOT NULL REFERENCES wallets (id),
    agent_account_id UUID          REFERENCES accounts (id),
    amount           NUMERIC(12,2) NOT NULL CHECK (amount > 0),
    method           VARCHAR(30)   NOT NULL
        CHECK (method IN ('SIMULATED_CARD', 'AGENT_CASH')),
    reference        VARCHAR(100)  NOT NULL UNIQUE,
    created_at       TIMESTAMPTZ   NOT NULL DEFAULT now()
);

CREATE INDEX top_ups_wallet_id_idx ON top_ups (wallet_id);
CREATE INDEX top_ups_agent_account_id_idx ON top_ups (agent_account_id);
