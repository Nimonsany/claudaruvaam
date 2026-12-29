-- Phase 3 / 0005: addresses, server cart, delivery zones/rates, coupons, checkout totals.

CREATE TABLE IF NOT EXISTS addresses (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    label TEXT NOT NULL DEFAULT 'Home',
    full_name TEXT NOT NULL,
    phone TEXT NOT NULL,
    district TEXT NOT NULL,
    municipality TEXT NOT NULL,
    ward TEXT,
    street_address TEXT NOT NULL,
    landmark TEXT,
    is_default BOOLEAN NOT NULL DEFAULT false,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX IF NOT EXISTS addresses_one_default
    ON addresses (user_id) WHERE is_default;
CREATE INDEX IF NOT EXISTS addresses_user_idx ON addresses (user_id, is_default DESC, id);
DROP TRIGGER IF EXISTS addresses_set_updated_at ON addresses;
CREATE TRIGGER addresses_set_updated_at BEFORE UPDATE ON addresses
    FOR EACH ROW EXECUTE FUNCTION set_updated_at();

CREATE TABLE IF NOT EXISTS carts (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    user_id BIGINT NOT NULL UNIQUE REFERENCES users(id) ON DELETE CASCADE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
DROP TRIGGER IF EXISTS carts_set_updated_at ON carts;
CREATE TRIGGER carts_set_updated_at BEFORE UPDATE ON carts
    FOR EACH ROW EXECUTE FUNCTION set_updated_at();

CREATE TABLE IF NOT EXISTS cart_items (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    cart_id BIGINT NOT NULL REFERENCES carts(id) ON DELETE CASCADE,
    product_id BIGINT NOT NULL REFERENCES products(id) ON DELETE CASCADE,
    variant_id BIGINT REFERENCES product_variants(id) ON DELETE CASCADE,
    quantity INTEGER NOT NULL CHECK (quantity BETWEEN 1 AND 99),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX IF NOT EXISTS cart_items_unique_line
    ON cart_items (cart_id, product_id, COALESCE(variant_id, 0));
DROP TRIGGER IF EXISTS cart_items_set_updated_at ON cart_items;
CREATE TRIGGER cart_items_set_updated_at BEFORE UPDATE ON cart_items
    FOR EACH ROW EXECUTE FUNCTION set_updated_at();

CREATE TABLE IF NOT EXISTS delivery_zones (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    name TEXT NOT NULL UNIQUE,
    description TEXT,
    is_active BOOLEAN NOT NULL DEFAULT true,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
DROP TRIGGER IF EXISTS delivery_zones_set_updated_at ON delivery_zones;
CREATE TRIGGER delivery_zones_set_updated_at BEFORE UPDATE ON delivery_zones
    FOR EACH ROW EXECUTE FUNCTION set_updated_at();

CREATE TABLE IF NOT EXISTS delivery_rates (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    zone_id BIGINT REFERENCES delivery_zones(id) ON DELETE SET NULL,
    district TEXT NOT NULL,
    municipality TEXT,
    fee_paisa BIGINT NOT NULL CHECK (fee_paisa >= 0),
    free_threshold_paisa BIGINT CHECK (free_threshold_paisa IS NULL OR free_threshold_paisa >= 0),
    eta_min_days INTEGER NOT NULL DEFAULT 1 CHECK (eta_min_days >= 0),
    eta_max_days INTEGER NOT NULL DEFAULT 3 CHECK (eta_max_days >= eta_min_days),
    cod_available BOOLEAN NOT NULL DEFAULT true,
    is_active BOOLEAN NOT NULL DEFAULT true,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX IF NOT EXISTS delivery_rates_place_unique
    ON delivery_rates (lower(district), lower(COALESCE(municipality, '')));
DROP TRIGGER IF EXISTS delivery_rates_set_updated_at ON delivery_rates;
CREATE TRIGGER delivery_rates_set_updated_at BEFORE UPDATE ON delivery_rates
    FOR EACH ROW EXECUTE FUNCTION set_updated_at();

INSERT INTO delivery_zones (name, description) VALUES
    ('Inside Valley', 'Kathmandu valley delivery'),
    ('Bagmati', 'Bagmati province delivery'),
    ('Nationwide', 'Rest of Nepal')
ON CONFLICT (name) DO NOTHING;

INSERT INTO delivery_rates (district, municipality, fee_paisa, free_threshold_paisa, eta_min_days, eta_max_days)
VALUES
    ('Chitwan', 'Bharatpur', 10000, 200000, 1, 2),
    ('Chitwan', NULL, 12000, 200000, 1, 3),
    ('Kathmandu', NULL, 15000, 250000, 1, 2),
    ('Lalitpur', NULL, 15000, 250000, 1, 2),
    ('Bhaktapur', NULL, 15000, 250000, 1, 3),
    ('Kaski', 'Pokhara', 15000, 250000, 2, 4)
ON CONFLICT DO NOTHING;

CREATE TABLE IF NOT EXISTS coupons (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    code TEXT NOT NULL,
    scope TEXT NOT NULL DEFAULT 'platform' CHECK (scope IN ('platform', 'shop')),
    shop_id BIGINT REFERENCES shops(id) ON DELETE CASCADE,
    discount_type TEXT NOT NULL CHECK (discount_type IN ('percent', 'fixed')),
    discount_value BIGINT NOT NULL CHECK (discount_value > 0),
    max_discount_paisa BIGINT CHECK (max_discount_paisa IS NULL OR max_discount_paisa >= 0),
    min_spend_paisa BIGINT NOT NULL DEFAULT 0 CHECK (min_spend_paisa >= 0),
    starts_at TIMESTAMPTZ,
    ends_at TIMESTAMPTZ,
    usage_limit INTEGER CHECK (usage_limit IS NULL OR usage_limit > 0),
    per_user_limit INTEGER NOT NULL DEFAULT 1 CHECK (per_user_limit > 0),
    used_count INTEGER NOT NULL DEFAULT 0 CHECK (used_count >= 0),
    is_active BOOLEAN NOT NULL DEFAULT true,
    created_by BIGINT REFERENCES users(id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CHECK ((scope = 'shop' AND shop_id IS NOT NULL) OR (scope = 'platform' AND shop_id IS NULL)),
    CHECK (discount_type <> 'percent' OR discount_value BETWEEN 1 AND 100)
);
CREATE UNIQUE INDEX IF NOT EXISTS coupons_code_unique ON coupons (lower(code));
CREATE INDEX IF NOT EXISTS coupons_shop_idx ON coupons (shop_id, is_active);
DROP TRIGGER IF EXISTS coupons_set_updated_at ON coupons;
CREATE TRIGGER coupons_set_updated_at BEFORE UPDATE ON coupons
    FOR EACH ROW EXECUTE FUNCTION set_updated_at();

INSERT INTO coupons (code, scope, discount_type, discount_value, max_discount_paisa, min_spend_paisa, usage_limit, per_user_limit)
VALUES ('WELCOME10', 'platform', 'percent', 10, 50000, 100000, NULL, 1)
ON CONFLICT DO NOTHING;

ALTER TABLE checkout_groups ADD COLUMN IF NOT EXISTS payment_method TEXT NOT NULL DEFAULT 'cod';
ALTER TABLE checkout_groups ADD COLUMN IF NOT EXISTS payment_status TEXT NOT NULL DEFAULT 'unpaid';
ALTER TABLE checkout_groups ADD COLUMN IF NOT EXISTS subtotal_paisa BIGINT NOT NULL DEFAULT 0;
ALTER TABLE checkout_groups ADD COLUMN IF NOT EXISTS discount_paisa BIGINT NOT NULL DEFAULT 0;
ALTER TABLE checkout_groups ADD COLUMN IF NOT EXISTS delivery_fee_paisa BIGINT NOT NULL DEFAULT 0;
ALTER TABLE checkout_groups ADD COLUMN IF NOT EXISTS total_paisa BIGINT NOT NULL DEFAULT 0;
ALTER TABLE checkout_groups ADD COLUMN IF NOT EXISTS coupon_id BIGINT REFERENCES coupons(id) ON DELETE SET NULL;
ALTER TABLE checkout_groups ADD COLUMN IF NOT EXISTS expires_at TIMESTAMPTZ;
ALTER TABLE checkout_groups ADD COLUMN IF NOT EXISTS paid_at TIMESTAMPTZ;
ALTER TABLE checkout_groups ADD COLUMN IF NOT EXISTS updated_at TIMESTAMPTZ NOT NULL DEFAULT now();
DROP TRIGGER IF EXISTS checkout_groups_set_updated_at ON checkout_groups;
CREATE TRIGGER checkout_groups_set_updated_at BEFORE UPDATE ON checkout_groups
    FOR EACH ROW EXECUTE FUNCTION set_updated_at();

CREATE TABLE IF NOT EXISTS coupon_redemptions (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    coupon_id BIGINT NOT NULL REFERENCES coupons(id) ON DELETE RESTRICT,
    user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE RESTRICT,
    checkout_id BIGINT NOT NULL UNIQUE REFERENCES checkout_groups(id) ON DELETE RESTRICT,
    discount_paisa BIGINT NOT NULL CHECK (discount_paisa >= 0),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS coupon_redemptions_user_idx ON coupon_redemptions (coupon_id, user_id);

ALTER TABLE orders ADD COLUMN IF NOT EXISTS discount_paisa BIGINT NOT NULL DEFAULT 0
    CHECK (discount_paisa >= 0);
ALTER TABLE orders ADD COLUMN IF NOT EXISTS coupon_id BIGINT REFERENCES coupons(id) ON DELETE SET NULL;
ALTER TABLE orders ADD COLUMN IF NOT EXISTS address_id BIGINT REFERENCES addresses(id) ON DELETE SET NULL;
ALTER TABLE orders ADD COLUMN IF NOT EXISTS estimated_delivery_days INTEGER;
DO $$
DECLARE c RECORD;
BEGIN
    FOR c IN
        SELECT conname FROM pg_constraint
        WHERE conrelid = 'orders'::regclass AND contype = 'c'
          AND pg_get_constraintdef(oid) LIKE '%total_paisa =%'
    LOOP
        EXECUTE format('ALTER TABLE orders DROP CONSTRAINT %I', c.conname);
    END LOOP;
    ALTER TABLE orders ADD CONSTRAINT orders_total_check
        CHECK (total_paisa = subtotal_paisa + delivery_fee_paisa - discount_paisa);
END $$;

CREATE TABLE IF NOT EXISTS stock_reservations (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    checkout_id BIGINT NOT NULL REFERENCES checkout_groups(id) ON DELETE CASCADE,
    order_id BIGINT REFERENCES orders(id) ON DELETE CASCADE,
    product_id BIGINT NOT NULL REFERENCES products(id) ON DELETE RESTRICT,
    variant_id BIGINT REFERENCES product_variants(id) ON DELETE RESTRICT,
    quantity INTEGER NOT NULL CHECK (quantity > 0),
    status TEXT NOT NULL DEFAULT 'reserved'
        CHECK (status IN ('reserved', 'confirmed', 'released', 'expired')),
    expires_at TIMESTAMPTZ NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS stock_reservations_expiry_idx
    ON stock_reservations (status, expires_at);
DROP TRIGGER IF EXISTS stock_reservations_set_updated_at ON stock_reservations;
CREATE TRIGGER stock_reservations_set_updated_at BEFORE UPDATE ON stock_reservations
    FOR EACH ROW EXECUTE FUNCTION set_updated_at();
