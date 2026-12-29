-- Phase 3 / 0006: expanded order lifecycle, shipments and order timeline.

ALTER TABLE orders ADD COLUMN IF NOT EXISTS packed_at TIMESTAMPTZ;
ALTER TABLE orders ADD COLUMN IF NOT EXISTS shipped_at TIMESTAMPTZ;
ALTER TABLE orders ADD COLUMN IF NOT EXISTS out_for_delivery_at TIMESTAMPTZ;
ALTER TABLE orders ADD COLUMN IF NOT EXISTS delivered_at TIMESTAMPTZ;
ALTER TABLE orders ADD COLUMN IF NOT EXISTS cancelled_at TIMESTAMPTZ;
ALTER TABLE orders ADD COLUMN IF NOT EXISTS cancellation_reason TEXT;
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_constraint WHERE conname = 'orders_status_check') THEN
        ALTER TABLE orders DROP CONSTRAINT orders_status_check;
    END IF;
    ALTER TABLE orders ADD CONSTRAINT orders_status_check CHECK (status IN (
        'pending_payment', 'pending', 'confirmed', 'packed', 'shipped',
        'out_for_delivery', 'delivered', 'failed_delivery', 'cancelled',
        'return_requested', 'returned'
    ));
END $$;
UPDATE orders SET delivered_at = updated_at
WHERE status = 'delivered' AND delivered_at IS NULL;

CREATE TABLE IF NOT EXISTS shipments (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    order_id BIGINT NOT NULL UNIQUE REFERENCES orders(id) ON DELETE CASCADE,
    carrier TEXT,
    tracking_number TEXT,
    status TEXT NOT NULL DEFAULT 'pending' CHECK (status IN (
        'pending', 'packed', 'shipped', 'out_for_delivery', 'delivered',
        'failed_delivery', 'returned', 'cancelled'
    )),
    assigned_to BIGINT REFERENCES users(id) ON DELETE SET NULL,
    estimated_delivery_at TIMESTAMPTZ,
    shipped_at TIMESTAMPTZ,
    delivered_at TIMESTAMPTZ,
    proof_note TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS shipments_tracking_idx ON shipments (tracking_number);
DROP TRIGGER IF EXISTS shipments_set_updated_at ON shipments;
CREATE TRIGGER shipments_set_updated_at BEFORE UPDATE ON shipments
    FOR EACH ROW EXECUTE FUNCTION set_updated_at();

INSERT INTO shipments (order_id, status, shipped_at, delivered_at)
SELECT id,
       CASE WHEN status = 'delivered' THEN 'delivered'
            WHEN status = 'shipped' THEN 'shipped'
            WHEN status = 'cancelled' THEN 'cancelled'
            ELSE 'pending' END,
       CASE WHEN status IN ('shipped', 'delivered') THEN updated_at END,
       CASE WHEN status = 'delivered' THEN updated_at END
FROM orders
ON CONFLICT (order_id) DO NOTHING;

CREATE TABLE IF NOT EXISTS shipment_items (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    shipment_id BIGINT NOT NULL REFERENCES shipments(id) ON DELETE CASCADE,
    order_item_id BIGINT NOT NULL REFERENCES order_items(id) ON DELETE CASCADE,
    quantity INTEGER NOT NULL CHECK (quantity > 0),
    UNIQUE (shipment_id, order_item_id)
);

CREATE TABLE IF NOT EXISTS tracking_events (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    shipment_id BIGINT NOT NULL REFERENCES shipments(id) ON DELETE CASCADE,
    status TEXT NOT NULL,
    location TEXT,
    note TEXT,
    created_by BIGINT REFERENCES users(id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS tracking_events_shipment_idx
    ON tracking_events (shipment_id, created_at DESC);

CREATE TABLE IF NOT EXISTS order_events (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    order_id BIGINT NOT NULL REFERENCES orders(id) ON DELETE CASCADE,
    actor_id BIGINT REFERENCES users(id) ON DELETE SET NULL,
    event_type TEXT NOT NULL,
    from_status TEXT,
    to_status TEXT,
    message TEXT,
    metadata JSONB NOT NULL DEFAULT '{}'::jsonb,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS order_events_order_idx ON order_events (order_id, created_at);

INSERT INTO order_events (order_id, event_type, to_status, message, created_at)
SELECT id, 'created', status, 'Order created', created_at FROM orders
WHERE NOT EXISTS (SELECT 1 FROM order_events WHERE order_events.order_id = orders.id);
