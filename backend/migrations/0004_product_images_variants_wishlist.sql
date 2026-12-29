-- Phase 3 / 0004: product images, variants and wishlist.

CREATE TABLE IF NOT EXISTS product_images (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    product_id BIGINT NOT NULL REFERENCES products(id) ON DELETE CASCADE,
    url TEXT NOT NULL,
    alt_text TEXT,
    sort_order INTEGER NOT NULL DEFAULT 0,
    is_primary BOOLEAN NOT NULL DEFAULT false,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (product_id, url)
);
CREATE UNIQUE INDEX IF NOT EXISTS product_images_one_primary
    ON product_images (product_id) WHERE is_primary;
CREATE INDEX IF NOT EXISTS product_images_product_idx
    ON product_images (product_id, sort_order, id);

INSERT INTO product_images (product_id, url, sort_order, is_primary)
SELECT id, image_url, 0, true FROM products
WHERE image_url IS NOT NULL AND image_url <> ''
ON CONFLICT (product_id, url) DO NOTHING;

CREATE TABLE IF NOT EXISTS product_variants (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    product_id BIGINT NOT NULL REFERENCES products(id) ON DELETE CASCADE,
    name TEXT NOT NULL CHECK (char_length(name) BETWEEN 1 AND 160),
    sku TEXT,
    attributes JSONB NOT NULL DEFAULT '{}'::jsonb,
    price_paisa BIGINT CHECK (price_paisa IS NULL OR price_paisa >= 0),
    stock INTEGER NOT NULL DEFAULT 0 CHECK (stock >= 0),
    image_url TEXT,
    is_active BOOLEAN NOT NULL DEFAULT true,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX IF NOT EXISTS product_variants_product_name_unique
    ON product_variants (product_id, lower(name));
CREATE INDEX IF NOT EXISTS product_variants_product_idx
    ON product_variants (product_id, is_active);
DROP TRIGGER IF EXISTS product_variants_set_updated_at ON product_variants;
CREATE TRIGGER product_variants_set_updated_at BEFORE UPDATE ON product_variants
    FOR EACH ROW EXECUTE FUNCTION set_updated_at();

DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_constraint WHERE conname = 'inventory_movements_variant_fk') THEN
        ALTER TABLE inventory_movements
            ADD CONSTRAINT inventory_movements_variant_fk
            FOREIGN KEY (variant_id) REFERENCES product_variants(id) ON DELETE SET NULL;
    END IF;
END $$;

CREATE TABLE IF NOT EXISTS wishlists (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    product_id BIGINT NOT NULL REFERENCES products(id) ON DELETE CASCADE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (user_id, product_id)
);
CREATE INDEX IF NOT EXISTS wishlists_user_idx ON wishlists (user_id, created_at DESC);

ALTER TABLE order_items ADD COLUMN IF NOT EXISTS variant_id BIGINT
    REFERENCES product_variants(id) ON DELETE RESTRICT;
ALTER TABLE order_items ADD COLUMN IF NOT EXISTS variant_name TEXT;
ALTER TABLE order_items DROP CONSTRAINT IF EXISTS order_items_order_id_product_id_key;
CREATE UNIQUE INDEX IF NOT EXISTS order_items_order_product_variant_unique
    ON order_items (order_id, product_id, COALESCE(variant_id, 0));
