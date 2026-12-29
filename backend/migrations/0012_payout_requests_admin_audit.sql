-- Phase 3 / 0012: align schema with payout requests, admin audit and refund processing.

CREATE TABLE IF NOT EXISTS payout_requests (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    shop_id BIGINT NOT NULL REFERENCES shops(id) ON DELETE RESTRICT,
    payout_account_id BIGINT REFERENCES payout_accounts(id) ON DELETE SET NULL,
    amount_paisa BIGINT NOT NULL CHECK (amount_paisa > 0),
    method TEXT NOT NULL DEFAULT 'bank',
    status TEXT NOT NULL DEFAULT 'requested' CHECK (status IN (
        'requested', 'approved', 'processing', 'paid', 'rejected', 'failed', 'cancelled'
    )),
    provider_ref TEXT,
    note TEXT,
    requested_by BIGINT REFERENCES users(id) ON DELETE SET NULL,
    processed_by BIGINT REFERENCES users(id) ON DELETE SET NULL,
    processed_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS payout_requests_shop_idx
    ON payout_requests (shop_id, created_at DESC);
CREATE INDEX IF NOT EXISTS payout_requests_status_idx
    ON payout_requests (status, created_at);
DROP TRIGGER IF EXISTS payout_requests_set_updated_at ON payout_requests;
CREATE TRIGGER payout_requests_set_updated_at BEFORE UPDATE ON payout_requests
    FOR EACH ROW EXECUTE FUNCTION set_updated_at();

CREATE TABLE IF NOT EXISTS admin_audit_logs (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    actor_id BIGINT NOT NULL REFERENCES users(id) ON DELETE RESTRICT,
    action TEXT NOT NULL,
    entity_type TEXT NOT NULL,
    entity_id BIGINT,
    details JSONB NOT NULL DEFAULT '{}'::jsonb,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS admin_audit_logs_created_idx
    ON admin_audit_logs (created_at DESC);
CREATE INDEX IF NOT EXISTS admin_audit_logs_entity_idx
    ON admin_audit_logs (entity_type, entity_id, created_at DESC);

ALTER TABLE refunds ADD COLUMN IF NOT EXISTS dispute_id BIGINT;
ALTER TABLE refunds ADD COLUMN IF NOT EXISTS processed_by BIGINT
    REFERENCES users(id) ON DELETE SET NULL;
ALTER TABLE refunds ADD COLUMN IF NOT EXISTS processed_at TIMESTAMPTZ;
DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_constraint WHERE conname = 'refunds_dispute_fk') THEN
        ALTER TABLE refunds ADD CONSTRAINT refunds_dispute_fk
            FOREIGN KEY (dispute_id) REFERENCES disputes(id) ON DELETE SET NULL;
    END IF;
END $$;
CREATE INDEX IF NOT EXISTS refunds_dispute_idx ON refunds (dispute_id);

ALTER TABLE settlements ADD COLUMN IF NOT EXISTS payout_request_id BIGINT
    REFERENCES payout_requests(id) ON DELETE SET NULL;
ALTER TABLE settlements ADD COLUMN IF NOT EXISTS amount_paisa BIGINT;
ALTER TABLE settlements ADD COLUMN IF NOT EXISTS provider_ref TEXT;
UPDATE settlements SET amount_paisa = total_paisa WHERE amount_paisa IS NULL;
CREATE INDEX IF NOT EXISTS settlements_payout_request_idx
    ON settlements (payout_request_id);

DO $$
DECLARE c RECORD;
BEGIN
    FOR c IN
        SELECT conname FROM pg_constraint
        WHERE conrelid = 'seller_ledger_entries'::regclass AND contype = 'c'
          AND pg_get_constraintdef(oid) LIKE '%entry_type%'
    LOOP
        EXECUTE format('ALTER TABLE seller_ledger_entries DROP CONSTRAINT %I', c.conname);
    END LOOP;
    ALTER TABLE seller_ledger_entries
        ADD CONSTRAINT seller_ledger_entries_entry_type_check
        CHECK (entry_type IN (
            'sale_credit', 'refund_debit', 'commission', 'payment_fee',
            'payout_debit', 'payout_reversal', 'adjustment'
        ));
END $$;

-- Checkout groups created before Phase 3 used the Phase 2 total columns on
-- orders only; keep their payment state explicit for the worker.
UPDATE checkout_groups
SET payment_status = 'cod_pending'
WHERE payment_method = 'cod' AND payment_status = 'unpaid';

ALTER TABLE seller_profiles ADD COLUMN IF NOT EXISTS citizenship_front_url TEXT;
ALTER TABLE seller_profiles ADD COLUMN IF NOT EXISTS citizenship_back_url TEXT;
ALTER TABLE shops ADD COLUMN IF NOT EXISTS logo_url TEXT;
ALTER TABLE shops ADD COLUMN IF NOT EXISTS banner_url TEXT;
ALTER TABLE shops ADD COLUMN IF NOT EXISTS return_policy TEXT;
ALTER TABLE shops ADD COLUMN IF NOT EXISTS shipping_policy TEXT;
