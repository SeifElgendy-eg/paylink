-- SYSTEM account + "PayLink revenue" wallet: fee income and commissions are booked here.
-- Fixed ids so code can find them. Role CUSTOMER (never admin rights), blocked, and
-- password_hash '!' matches no argon2 hash, so nobody can log in as it.

INSERT INTO accounts (id, full_name, phone_number, email, password_hash, role, verification_level, is_blocked)
VALUES ('00000000-0000-0000-0000-000000000001', 'PayLink System', 'SYSTEM',
        'system@paylink.local', '!', 'CUSTOMER', 'BASIC', true);

INSERT INTO wallets (id, account_id, currency)
VALUES ('00000000-0000-0000-0000-000000000002', '00000000-0000-0000-0000-000000000001', 'EGP');
