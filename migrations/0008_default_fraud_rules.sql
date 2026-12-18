-- Default fraud limits (section 5, FR-18, FR-19). Admins edit these rows at
-- runtime (FR-24); the chain runs in chain_order.
INSERT INTO fraud_rules (rule_type, chain_order, min_amount, max_amount, basic_daily_limit,
                         verified_daily_limit, max_count, window_seconds, block_minutes)
VALUES
    ('BLOCKED_ACCOUNT',      1, NULL, NULL,     NULL,    NULL,     NULL, NULL, NULL),
    ('VELOCITY',             2, NULL, NULL,     NULL,    NULL,     5,    60,   10),
    ('SINGLE_PAYMENT_LIMIT', 3, 5.00, 10000.00, NULL,    NULL,     NULL, NULL, NULL),
    ('DAILY_LIMIT',          4, NULL, NULL,     5000.00, 30000.00, NULL, NULL, NULL)
ON CONFLICT (rule_type) DO NOTHING;
