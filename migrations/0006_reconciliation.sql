CREATE TABLE reconciliation_reports (
    id                  UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    biller_id           UUID         NOT NULL REFERENCES billers (id),
    settlement_date     DATE         NOT NULL,
    source_file         VARCHAR(255) NOT NULL,
    total_matched       INT          NOT NULL,
    total_discrepancies INT          NOT NULL,
    generated_at        TIMESTAMPTZ  NOT NULL DEFAULT now()
);

CREATE INDEX reconciliation_reports_biller_id_idx ON reconciliation_reports (biller_id);

CREATE TABLE reconciliation_discrepancies (
    id                     UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    report_id              UUID          NOT NULL REFERENCES reconciliation_reports (id),
    payment_id             UUID          REFERENCES payments (id),
    payment_reference      VARCHAR(100)  NOT NULL,
    -- free text: a payment missing on the PayLink side has no PaymentStatus
    paylink_status         VARCHAR(20)   NOT NULL,
    biller_status          VARCHAR(50)   NOT NULL,
    amount_difference      NUMERIC(12,2) NOT NULL,
    resolved               BOOLEAN       NOT NULL DEFAULT false,
    resolved_by_account_id UUID          REFERENCES accounts (id),
    resolved_at            TIMESTAMPTZ
);

CREATE INDEX reconciliation_discrepancies_report_id_idx ON reconciliation_discrepancies (report_id);
CREATE INDEX reconciliation_discrepancies_payment_id_idx ON reconciliation_discrepancies (payment_id);
CREATE INDEX reconciliation_discrepancies_resolved_by_idx ON reconciliation_discrepancies (resolved_by_account_id);
