-- Phase 3 / 0003: seller onboarding, payout accounts, richer products, inventory ledger.

CREATE TABLE IF NOT EXISTS seller_profiles (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    user_id BIGINT NOT NULL UNIQUE REFERENCES users(id) ON DELETE RESTRICT,
    shop_id BIGINT UNIQUE REFERENCES shops(id) ON DELETE SET NULL,
    legal_name TEXT,
    pan_vat_number TEXT,
    citizenship_number TEXT,
    citizenship_image_url TEXT,
    business_registration_url TEXT,
    verification_status TEXT NOT NULL DEFAULT 'pending'
        CHECK (verification_status IN ('pending', 'verified', 'rejected')),
    verified_at TIMESTAMPTZ,
    rejection_reason TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
DROP TRIGGER IF EXISTS seller_profiles_set_updated_at ON seller_profiles;
CREATE TRIGGER seller_profiles_set_updated_at BEFORE UPDATE ON seller_profiles
    FOR EACH ROW EXECUTE FUNCTION set_updated_at();

CREATE TABLE IF NOT EXISTS payout_accounts (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    shop_id BIGINT NOT NULL REFERENCES shops(id) ON DELETE CASCADE,
    method TEXT NOT NULL DEFAULT 'bank' CHECK (method IN ('bank', 'esewa', 'khalti')),
    account_name TEXT,
    account_number TEXT NOT NULL,
    bank_name TEXT,
    branch TEXT,
    is_primary BOOLEAN NOT NULL DEFAULT false,
    verification_status TEXT NOT NULL DEFAULT 'pending'
        CHECK (verification_status IN ('pending', 'verified', 'rejected')),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX IF NOT EXISTS payout_accounts_one_primary
    ON payout_accounts (shop_id) WHERE is_primary;
CREATE INDEX IF NOT EXISTS payout_accounts_shop_idx ON payout_accounts (shop_id);
DROP TRIGGER IF EXISTS payout_accounts_set_updated_at ON payout_accounts;
CREATE TRIGGER payout_accounts_set_updated_at BEFORE UPDATE ON payout_accounts
    FOR EACH ROW EXECUTE FUNCTION set_updated_at();

ALTER TABLE products ADD COLUMN IF NOT EXISTS brand TEXT;
ALTER TABLE products ADD COLUMN IF NOT EXISTS sku TEXT;
ALTER TABLE products ADD COLUMN IF NOT EXISTS compare_at_price_paisa BIGINT
    CHECK (compare_at_price_paisa IS NULL OR compare_at_price_paisa >= 0);
ALTER TABLE products ADD COLUMN IF NOT EXISTS sale_price_paisa BIGINT
    CHECK (sale_price_paisa IS NULL OR sale_price_paisa >= 0);
ALTER TABLE products ADD COLUMN IF NOT EXISTS sale_starts_at TIMESTAMPTZ;
ALTER TABLE products ADD COLUMN IF NOT EXISTS sale_ends_at TIMESTAMPTZ;
ALTER TABLE products ADD COLUMN IF NOT EXISTS highlights TEXT;
ALTER TABLE products ADD COLUMN IF NOT EXISTS specifications JSONB NOT NULL DEFAULT '{}'::jsonb;
ALTER TABLE products ADD COLUMN IF NOT EXISTS low_stock_threshold INTEGER NOT NULL DEFAULT 5
    CHECK (low_stock_threshold >= 0);
ALTER TABLE products ADD COLUMN IF NOT EXISTS weight_grams INTEGER
    CHECK (weight_grams IS NULL OR weight_grams >= 0);
ALTER TABLE products ADD COLUMN IF NOT EXISTS moderation_status TEXT NOT NULL DEFAULT 'approved';
ALTER TABLE products ADD COLUMN IF NOT EXISTS moderation_reason TEXT;
ALTER TABLE products ADD COLUMN IF NOT EXISTS sold_count BIGINT NOT NULL DEFAULT 0 CHECK (sold_count >= 0);
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_constraint WHERE conname = 'products_moderation_status_check') THEN
        ALTER TABLE products DROP CONSTRAINT products_moderation_status_check;
    END IF;
    ALTER TABLE products ADD CONSTRAINT products_moderation_status_check
        CHECK (moderation_status IN ('pending', 'approved', 'rejected'));
END $$;
CREATE UNIQUE INDEX IF NOT EXISTS products_shop_sku_unique
    ON products (shop_id, lower(sku)) WHERE sku IS NOT NULL AND sku <> '';
CREATE INDEX IF NOT EXISTS products_moderation_idx ON products (moderation_status, created_at DESC);
CREATE INDEX IF NOT EXISTS products_sold_idx ON products (sold_count DESC);

CREATE TABLE IF NOT EXISTS inventory_movements (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    shop_id BIGINT NOT NULL REFERENCES shops(id) ON DELETE RESTRICT,
    product_id BIGINT NOT NULL REFERENCES products(id) ON DELETE RESTRICT,
    variant_id BIGINT,
    delta INTEGER NOT NULL,
    reason TEXT NOT NULL,
    reference_type TEXT,
    reference_id BIGINT,
    note TEXT,
    created_by BIGINT REFERENCES users(id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS inventory_movements_product_idx
    ON inventory_movements (product_id, created_at DESC);
CREATE INDEX IF NOT EXISTS inventory_movements_shop_idx
    ON inventory_movements (shop_id, created_at DESC);
