-- Phase 3 / 0010: returns, inspections and disputes.

CREATE TABLE IF NOT EXISTS returns (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    order_id BIGINT NOT NULL REFERENCES orders(id) ON DELETE RESTRICT,
    customer_id BIGINT NOT NULL REFERENCES users(id) ON DELETE RESTRICT,
    shop_id BIGINT NOT NULL REFERENCES shops(id) ON DELETE RESTRICT,
    reason TEXT NOT NULL CHECK (reason IN (
        'damaged', 'wrong_item', 'not_as_described', 'missing_item',
        'quality_issue', 'changed_mind', 'other'
    )),
    description TEXT,
    image_urls JSONB NOT NULL DEFAULT '[]'::jsonb,
    status TEXT NOT NULL DEFAULT 'requested' CHECK (status IN (
        'requested', 'approved', 'rejected', 'received', 'inspected',
        'refund_pending', 'refunded', 'closed'
    )),
    seller_decision_note TEXT,
    inspection_note TEXT,
    refund_amount_paisa BIGINT CHECK (refund_amount_paisa IS NULL OR refund_amount_paisa >= 0),
    requested_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    decided_at TIMESTAMPTZ,
    received_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS returns_customer_idx ON returns (customer_id, created_at DESC);
CREATE INDEX IF NOT EXISTS returns_shop_idx ON returns (shop_id, status, created_at DESC);
DROP TRIGGER IF EXISTS returns_set_updated_at ON returns;
CREATE TRIGGER returns_set_updated_at BEFORE UPDATE ON returns
    FOR EACH ROW EXECUTE FUNCTION set_updated_at();

CREATE TABLE IF NOT EXISTS return_items (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    return_id BIGINT NOT NULL REFERENCES returns(id) ON DELETE CASCADE,
    order_item_id BIGINT NOT NULL REFERENCES order_items(id) ON DELETE RESTRICT,
    quantity INTEGER NOT NULL CHECK (quantity > 0),
    condition TEXT,
    UNIQUE (return_id, order_item_id)
);

DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_constraint WHERE conname = 'refunds_return_fk') THEN
        ALTER TABLE refunds ADD CONSTRAINT refunds_return_fk
            FOREIGN KEY (return_id) REFERENCES returns(id) ON DELETE SET NULL;
    END IF;
END $$;

CREATE TABLE IF NOT EXISTS disputes (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    order_id BIGINT NOT NULL REFERENCES orders(id) ON DELETE RESTRICT,
    return_id BIGINT REFERENCES returns(id) ON DELETE SET NULL,
    customer_id BIGINT NOT NULL REFERENCES users(id) ON DELETE RESTRICT,
    shop_id BIGINT NOT NULL REFERENCES shops(id) ON DELETE RESTRICT,
    type TEXT NOT NULL CHECK (type IN (
        'not_received', 'damaged', 'wrong_item', 'refund_not_received',
        'seller_unresponsive', 'other'
    )),
    description TEXT NOT NULL CHECK (char_length(description) BETWEEN 3 AND 4000),
    status TEXT NOT NULL DEFAULT 'open' CHECK (status IN (
        'open', 'seller_responded', 'under_review', 'resolved_refund',
        'resolved_no_refund', 'closed'
    )),
    resolution_note TEXT,
    resolved_by BIGINT REFERENCES users(id) ON DELETE SET NULL,
    resolved_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS disputes_status_idx ON disputes (status, created_at DESC);
CREATE INDEX IF NOT EXISTS disputes_customer_idx ON disputes (customer_id, created_at DESC);
CREATE INDEX IF NOT EXISTS disputes_shop_idx ON disputes (shop_id, status, created_at DESC);
DROP TRIGGER IF EXISTS disputes_set_updated_at ON disputes;
CREATE TRIGGER disputes_set_updated_at BEFORE UPDATE ON disputes
    FOR EACH ROW EXECUTE FUNCTION set_updated_at();

CREATE TABLE IF NOT EXISTS dispute_messages (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    dispute_id BIGINT NOT NULL REFERENCES disputes(id) ON DELETE CASCADE,
    sender_id BIGINT NOT NULL REFERENCES users(id) ON DELETE RESTRICT,
    sender_role TEXT NOT NULL,
    message TEXT NOT NULL CHECK (char_length(message) BETWEEN 1 AND 4000),
    image_urls JSONB NOT NULL DEFAULT '[]'::jsonb,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS dispute_messages_dispute_idx
    ON dispute_messages (dispute_id, created_at);
