CREATE TABLE notifications (
    id            UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    payment_id    UUID         NOT NULL REFERENCES payments (id),
    account_id    UUID         NOT NULL REFERENCES accounts (id),
    channel       VARCHAR(20)  NOT NULL CHECK (channel IN ('SMS', 'EMAIL', 'PUSH')),
    recipient     VARCHAR(150) NOT NULL,
    message       TEXT         NOT NULL,
    status        VARCHAR(20)  NOT NULL
        CHECK (status IN ('PENDING', 'SENT', 'FAILED', 'UNDELIVERED')),
    retry_count   SMALLINT     NOT NULL DEFAULT 0,
    next_retry_at TIMESTAMPTZ,
    sent_at       TIMESTAMPTZ
);

CREATE INDEX notifications_payment_id_idx ON notifications (payment_id);
CREATE INDEX notifications_account_id_idx ON notifications (account_id);
CREATE INDEX notifications_status_next_retry_idx ON notifications (status, next_retry_at);
