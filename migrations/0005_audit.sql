-- Append-only audit trail (FR-25 / NFR-5). actor_account_id is NULL for SYSTEM / BILLER actions.

CREATE TABLE audit_logs (
    id               UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    actor_account_id UUID         REFERENCES accounts (id),
    actor_type       VARCHAR(20)  NOT NULL CHECK (actor_type IN ('USER', 'SYSTEM', 'BILLER')),
    action           VARCHAR(100) NOT NULL,
    entity_type      VARCHAR(50)  NOT NULL,
    entity_id        UUID         NOT NULL,
    reason           TEXT         NOT NULL,
    created_at       TIMESTAMPTZ  NOT NULL DEFAULT now(),
    CHECK (actor_type <> 'USER' OR actor_account_id IS NOT NULL)
);

CREATE INDEX audit_logs_actor_account_id_idx ON audit_logs (actor_account_id);
CREATE INDEX audit_logs_entity_idx ON audit_logs (entity_type, entity_id);

CREATE FUNCTION audit_logs_block_changes() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'audit_logs is append-only: % is not allowed', TG_OP;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER audit_logs_no_update_delete
    BEFORE UPDATE OR DELETE ON audit_logs
    FOR EACH ROW EXECUTE FUNCTION audit_logs_block_changes();

CREATE TRIGGER audit_logs_no_truncate
    BEFORE TRUNCATE ON audit_logs
    FOR EACH STATEMENT EXECUTE FUNCTION audit_logs_block_changes();
