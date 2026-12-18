-- Demo biller catalog (Track 2). NOT a migration: the app applies it at
-- startup when SEED_DEMO_DATA=true (docker-compose sets it), so tests that
-- create their own billers never clash with it. Safe to run on every start.
-- Fees follow section 5 of docs/requirements.md; admins change them later
-- through fee_rules (FR-24).

INSERT INTO billers (name, code, protocol, adapter_key, is_active) VALUES
    ('ElectroCo', 'ELECTROCO', 'REST_JSON', 'electroco_v1', true),
    ('AquaCo',    'AQUACO',    'SOAP_XML',  'aquaco',       true),
    ('TopUpNet',  'TOPUPNET',  'REST_ASYNC','topupnet',     true),
    -- Optional batch biller: no adapter yet, so it stays hidden.
    ('NetCo',     'NETCO',     'BATCH_FILE','netco',        false)
ON CONFLICT (code) DO NOTHING;

INSERT INTO biller_services (biller_id, name, required_fields, min_amount, max_amount)
SELECT b.id, s.name, s.fields::jsonb, s.min_amount, s.max_amount
FROM (VALUES
    ('ELECTROCO', 'Electricity bill', '["meter_number"]',   5.00, 10000.00),
    ('AQUACO',    'Water bill',       '["account_number"]', 5.00, 10000.00),
    ('TOPUPNET',  'Mobile top-up',    '["phone_number"]',   5.00,  1000.00),
    ('NETCO',     'Internet bill',    '["account_number"]', 5.00, 10000.00)
) AS s(code, name, fields, min_amount, max_amount)
JOIN billers b ON b.code = s.code
WHERE NOT EXISTS (
    SELECT 1 FROM biller_services x WHERE x.biller_id = b.id AND x.name = s.name
);

INSERT INTO fee_rules (biller_service_id, fee_type, fixed_amount, percentage_rate, min_fee,
                       tier_threshold, tier_above_fee)
SELECT s.id, r.fee_type, r.fixed_amount, r.percentage_rate, r.min_fee, r.tier_threshold,
       r.tier_above_fee
FROM (VALUES
    ('ELECTROCO', 'FIXED',      2.50::numeric, NULL::numeric, NULL::numeric, NULL::numeric, NULL::numeric),
    ('AQUACO',    'FIXED',      2.50,          NULL,          NULL,          NULL,          NULL),
    ('TOPUPNET',  'PERCENTAGE', NULL,          0.015,         1.00,          NULL,          NULL),
    ('NETCO',     'TIERED',     2.00,          NULL,          NULL,          200.00,        4.00)
) AS r(code, fee_type, fixed_amount, percentage_rate, min_fee, tier_threshold, tier_above_fee)
JOIN billers b ON b.code = r.code
JOIN biller_services s ON s.biller_id = b.id
ON CONFLICT (biller_service_id) DO NOTHING;
