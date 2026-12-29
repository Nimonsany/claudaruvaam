-- Phase 3 / 0007: online payments, commission, seller ledger, settlements and payouts.

ALTER TABLE orders ADD COLUMN IF NOT EXISTS commission_paisa BIGINT NOT NULL DEFAULT 0
    CHECK (commission_paisa >= 0);
ALTER TABLE orders ADD COLUMN IF NOT EXISTS payment_fee_paisa BIGINT NOT NULL DEFAULT 0
    CHECK (payment_fee_paisa >= 0);
ALTER TABLE orders ADD COLUMN IF NOT EXISTS seller_net_paisa BIGINT NOT NULL DEFAULT 0;
ALTER TABLE orders ADD COLUMN IF NOT EXISTS refunded_paisa BIGINT NOT NULL DEFAULT 0
    CHECK (refunded_paisa >= 0);
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_constraint WHERE conname = 'orders_payment_method_check') THEN
        ALTER TABLE orders DROP CONSTRAINT orders_payment_method_check;
    END IF;
    ALTER TABLE orders ADD CONSTRAINT orders_payment_method_check
        CHECK (payment_method IN ('cod', 'esewa', 'khalti'));
    IF EXISTS (SELECT 1 FROM pg_constraint WHERE conname = 'orders_payment_status_check') THEN
        ALTER TABLE orders DROP CONSTRAINT orders_payment_status_check;
    END IF;
    ALTER TABLE orders ADD CONSTRAINT orders_payment_status_check CHECK (payment_status IN (
        'unpaid', 'cod_pending', 'pending', 'paid', 'failed',
        'refund_pending', 'partially_refunded', 'refunded'
    ));
END $$;
UPDATE orders SET payment_status = 'cod_pending'
WHERE payment_method = 'cod' AND payment_status = 'unpaid' AND status <> 'delivered';
UPDATE orders SET payment_status = 'paid'
WHERE payment_method = 'cod' AND status = 'delivered';
UPDATE orders SET seller_net_paisa = total_paisa WHERE seller_net_paisa = 0;

CREATE TABLE IF NOT EXISTS commission_rules (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    category_id BIGINT REFERENCES categories(id) ON DELETE CASCADE,
    commission_bps INTEGER NOT NULL CHECK (commission_bps BETWEEN 0 AND 5000),
    payment_fee_bps INTEGER NOT NULL DEFAULT 0 CHECK (payment_fee_bps BETWEEN 0 AND 2000),
    is_active BOOLEAN NOT NULL DEFAULT true,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX IF NOT EXISTS commission_rules_category_unique
    ON commission_rules (COALESCE(category_id, 0));
DROP TRIGGER IF EXISTS commission_rules_set_updated_at ON commission_rules;
CREATE TRIGGER commission_rules_set_updated_at BEFORE UPDATE ON commission_rules
    FOR EACH ROW EXECUTE FUNCTION set_updated_at();

INSERT INTO commission_rules (category_id, commission_bps)
VALUES (NULL, 800)
ON CONFLICT DO NOTHING;
INSERT INTO commission_rules (category_id, commission_bps)
SELECT id, CASE slug
    WHEN 'electronics' THEN 500
    WHEN 'groceries' THEN 800
    WHEN 'fashion' THEN 1200
    WHEN 'beauty' THEN 1200
    WHEN 'handicrafts' THEN 1000
    WHEN 'home-living' THEN 1000
    WHEN 'sports' THEN 1000
    ELSE 800 END
FROM categories
ON CONFLICT DO NOTHING;

CREATE TABLE IF NOT EXISTS payment_attempts (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    attempt_ref TEXT NOT NULL UNIQUE DEFAULT gen_random_uuid()::text,
    checkout_id BIGINT NOT NULL REFERENCES checkout_groups(id) ON DELETE RESTRICT,
    customer_id BIGINT NOT NULL REFERENCES users(id) ON DELETE RESTRICT,
    provider TEXT NOT NULL CHECK (provider IN ('esewa', 'khalti')),
    amount_paisa BIGINT NOT NULL CHECK (amount_paisa > 0),
    status TEXT NOT NULL DEFAULT 'initiated' CHECK (status IN (
        'initiated', 'pending', 'paid', 'failed', 'cancelled', 'expired', 'refunded', 'partially_refunded'
    )),
    provider_ref TEXT,
    provider_transaction_id TEXT,
    raw_response JSONB,
    failure_reason TEXT,
    expires_at TIMESTAMPTZ,
    verified_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS payment_attempts_checkout_idx
    ON payment_attempts (checkout_id, created_at DESC);
CREATE INDEX IF NOT EXISTS payment_attempts_reconcile_idx
    ON payment_attempts (status, created_at);
CREATE UNIQUE INDEX IF NOT EXISTS payment_attempts_provider_ref_unique
    ON payment_attempts (provider, provider_ref) WHERE provider_ref IS NOT NULL;
DROP TRIGGER IF EXISTS payment_attempts_set_updated_at ON payment_attempts;
CREATE TRIGGER payment_attempts_set_updated_at BEFORE UPDATE ON payment_attempts
    FOR EACH ROW EXECUTE FUNCTION set_updated_at();

CREATE TABLE IF NOT EXISTS payments (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    checkout_id BIGINT NOT NULL REFERENCES checkout_groups(id) ON DELETE RESTRICT,
    attempt_id BIGINT UNIQUE REFERENCES payment_attempts(id) ON DELETE RESTRICT,
    provider TEXT NOT NULL CHECK (provider IN ('cod', 'esewa', 'khalti')),
    amount_paisa BIGINT NOT NULL CHECK (amount_paisa >= 0),
    status TEXT NOT NULL DEFAULT 'paid' CHECK (status IN ('paid', 'refunded', 'partially_refunded')),
    provider_transaction_id TEXT,
    raw_response JSONB,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS payments_checkout_idx ON payments (checkout_id);
DROP TRIGGER IF EXISTS payments_set_updated_at ON payments;
CREATE TRIGGER payments_set_updated_at BEFORE UPDATE ON payments
    FOR EACH ROW EXECUTE FUNCTION set_updated_at();

CREATE TABLE IF NOT EXISTS refunds (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    order_id BIGINT NOT NULL REFERENCES orders(id) ON DELETE RESTRICT,
    checkout_id BIGINT REFERENCES checkout_groups(id) ON DELETE SET NULL,
    payment_id BIGINT REFERENCES payments(id) ON DELETE SET NULL,
    return_id BIGINT,
    amount_paisa BIGINT NOT NULL CHECK (amount_paisa > 0),
    method TEXT NOT NULL CHECK (method IN ('cod', 'esewa', 'khalti', 'bank', 'manual')),
    status TEXT NOT NULL DEFAULT 'requested' CHECK (status IN (
        'requested', 'approved', 'processing', 'manual_required', 'completed', 'rejected', 'failed'
    )),
    reason TEXT,
    provider_ref TEXT,
    raw_response JSONB,
    requested_by BIGINT REFERENCES users(id) ON DELETE SET NULL,
    approved_by BIGINT REFERENCES users(id) ON DELETE SET NULL,
    completed_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS refunds_order_idx ON refunds (order_id, created_at DESC);
CREATE INDEX IF NOT EXISTS refunds_status_idx ON refunds (status, created_at);
DROP TRIGGER IF EXISTS refunds_set_updated_at ON refunds;
CREATE TRIGGER refunds_set_updated_at BEFORE UPDATE ON refunds
    FOR EACH ROW EXECUTE FUNCTION set_updated_at();

CREATE TABLE IF NOT EXISTS settlements (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    shop_id BIGINT NOT NULL REFERENCES shops(id) ON DELETE RESTRICT,
    period_start TIMESTAMPTZ,
    period_end TIMESTAMPTZ,
    total_paisa BIGINT NOT NULL,
    status TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'approved', 'paid', 'failed', 'cancelled')),
    approved_by BIGINT REFERENCES users(id) ON DELETE SET NULL,
    approved_at TIMESTAMPTZ,
    paid_at TIMESTAMPTZ,
    payout_reference TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS settlements_shop_idx ON settlements (shop_id, created_at DESC);
DROP TRIGGER IF EXISTS settlements_set_updated_at ON settlements;
CREATE TRIGGER settlements_set_updated_at BEFORE UPDATE ON settlements
    FOR EACH ROW EXECUTE FUNCTION set_updated_at();

CREATE TABLE IF NOT EXISTS seller_ledger_entries (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    shop_id BIGINT NOT NULL REFERENCES shops(id) ON DELETE RESTRICT,
    order_id BIGINT REFERENCES orders(id) ON DELETE SET NULL,
    entry_type TEXT NOT NULL CHECK (entry_type IN (
        'sale_credit', 'refund_debit', 'commission', 'payment_fee',
        'payout_debit', 'adjustment'
    )),
    amount_paisa BIGINT NOT NULL,
    status TEXT NOT NULL DEFAULT 'pending_reserve' CHECK (status IN (
        'pending_reserve', 'available', 'settled', 'paid', 'cancelled'
    )),
    reference_type TEXT NOT NULL,
    reference_id BIGINT NOT NULL,
    settlement_id BIGINT REFERENCES settlements(id) ON DELETE SET NULL,
    available_at TIMESTAMPTZ,
    note TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (shop_id, entry_type, reference_type, reference_id)
);
CREATE INDEX IF NOT EXISTS seller_ledger_shop_status_idx
    ON seller_ledger_entries (shop_id, status, available_at);
DROP TRIGGER IF EXISTS seller_ledger_set_updated_at ON seller_ledger_entries;
CREATE TRIGGER seller_ledger_set_updated_at BEFORE UPDATE ON seller_ledger_entries
    FOR EACH ROW EXECUTE FUNCTION set_updated_at();

CREATE TABLE IF NOT EXISTS settlement_items (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    settlement_id BIGINT NOT NULL REFERENCES settlements(id) ON DELETE CASCADE,
    ledger_entry_id BIGINT NOT NULL UNIQUE REFERENCES seller_ledger_entries(id) ON DELETE RESTRICT,
    amount_paisa BIGINT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS seller_balances (
    shop_id BIGINT PRIMARY KEY REFERENCES shops(id) ON DELETE CASCADE,
    pending_paisa BIGINT NOT NULL DEFAULT 0,
    available_paisa BIGINT NOT NULL DEFAULT 0,
    settled_unpaid_paisa BIGINT NOT NULL DEFAULT 0,
    paid_out_paisa BIGINT NOT NULL DEFAULT 0,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS payouts (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    settlement_id BIGINT NOT NULL UNIQUE REFERENCES settlements(id) ON DELETE RESTRICT,
    shop_id BIGINT NOT NULL REFERENCES shops(id) ON DELETE RESTRICT,
    payout_account_id BIGINT REFERENCES payout_accounts(id) ON DELETE SET NULL,
    amount_paisa BIGINT NOT NULL CHECK (amount_paisa > 0),
    method TEXT NOT NULL DEFAULT 'bank',
    reference TEXT,
    status TEXT NOT NULL DEFAULT 'paid' CHECK (status IN ('pending', 'paid', 'failed')),
    paid_by BIGINT REFERENCES users(id) ON DELETE SET NULL,
    paid_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
DROP TRIGGER IF EXISTS payouts_set_updated_at ON payouts;
CREATE TRIGGER payouts_set_updated_at BEFORE UPDATE ON payouts
    FOR EACH ROW EXECUTE FUNCTION set_updated_at();
