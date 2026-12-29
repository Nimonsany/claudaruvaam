-- Phase 3 / 0011: search, ranking signals, homepage merchandising and analytics.

CREATE EXTENSION IF NOT EXISTS pg_trgm;

ALTER TABLE products ADD COLUMN IF NOT EXISTS search_vector TSVECTOR
    GENERATED ALWAYS AS (
        setweight(to_tsvector('english', coalesce(name, '')), 'A') ||
        setweight(to_tsvector('english', coalesce(brand, '')), 'B') ||
        setweight(to_tsvector('english', coalesce(description, '')), 'C') ||
        setweight(to_tsvector('english', coalesce(highlights, '')), 'C')
    ) STORED;
CREATE INDEX IF NOT EXISTS products_search_vector_idx
    ON products USING GIN (search_vector);
CREATE INDEX IF NOT EXISTS products_name_trgm_idx
    ON products USING GIN (name gin_trgm_ops);
CREATE INDEX IF NOT EXISTS products_price_idx ON products (price_paisa);
CREATE INDEX IF NOT EXISTS products_rating_idx ON products (rating_avg DESC, rating_count DESC);

CREATE TABLE IF NOT EXISTS banners (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    title TEXT NOT NULL,
    subtitle TEXT,
    image_url TEXT,
    link_url TEXT,
    sort_order INTEGER NOT NULL DEFAULT 0,
    starts_at TIMESTAMPTZ,
    ends_at TIMESTAMPTZ,
    is_active BOOLEAN NOT NULL DEFAULT true,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS banners_active_idx ON banners (is_active, sort_order);
DROP TRIGGER IF EXISTS banners_set_updated_at ON banners;
CREATE TRIGGER banners_set_updated_at BEFORE UPDATE ON banners
    FOR EACH ROW EXECUTE FUNCTION set_updated_at();

INSERT INTO banners (title, subtitle, link_url, sort_order)
SELECT 'Made in Nepal, delivered to your door',
       'Shop local sellers with Cash on Delivery, eSewa and Khalti.',
       '/#/', 0
WHERE NOT EXISTS (SELECT 1 FROM banners);

CREATE TABLE IF NOT EXISTS flash_sales (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    name TEXT NOT NULL,
    starts_at TIMESTAMPTZ NOT NULL,
    ends_at TIMESTAMPTZ NOT NULL CHECK (ends_at > starts_at),
    is_active BOOLEAN NOT NULL DEFAULT true,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
DROP TRIGGER IF EXISTS flash_sales_set_updated_at ON flash_sales;
CREATE TRIGGER flash_sales_set_updated_at BEFORE UPDATE ON flash_sales
    FOR EACH ROW EXECUTE FUNCTION set_updated_at();

CREATE TABLE IF NOT EXISTS flash_sale_items (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    flash_sale_id BIGINT NOT NULL REFERENCES flash_sales(id) ON DELETE CASCADE,
    product_id BIGINT NOT NULL REFERENCES products(id) ON DELETE CASCADE,
    sale_price_paisa BIGINT NOT NULL CHECK (sale_price_paisa >= 0),
    stock_limit INTEGER CHECK (stock_limit IS NULL OR stock_limit > 0),
    sold_count INTEGER NOT NULL DEFAULT 0 CHECK (sold_count >= 0),
    UNIQUE (flash_sale_id, product_id)
);

CREATE TABLE IF NOT EXISTS product_views (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    product_id BIGINT NOT NULL REFERENCES products(id) ON DELETE CASCADE,
    user_id BIGINT REFERENCES users(id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS product_views_product_idx
    ON product_views (product_id, created_at DESC);

CREATE TABLE IF NOT EXISTS search_logs (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    user_id BIGINT REFERENCES users(id) ON DELETE SET NULL,
    query TEXT NOT NULL,
    result_count INTEGER NOT NULL DEFAULT 0,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS search_logs_created_idx ON search_logs (created_at DESC);

CREATE TABLE IF NOT EXISTS product_sales_daily (
    product_id BIGINT NOT NULL REFERENCES products(id) ON DELETE CASCADE,
    sale_date DATE NOT NULL,
    units_sold INTEGER NOT NULL DEFAULT 0,
    revenue_paisa BIGINT NOT NULL DEFAULT 0,
    PRIMARY KEY (product_id, sale_date)
);

CREATE TABLE IF NOT EXISTS seller_performance_daily (
    shop_id BIGINT NOT NULL REFERENCES shops(id) ON DELETE CASCADE,
    metric_date DATE NOT NULL,
    orders_count INTEGER NOT NULL DEFAULT 0,
    cancelled_count INTEGER NOT NULL DEFAULT 0,
    late_shipment_count INTEGER NOT NULL DEFAULT 0,
    revenue_paisa BIGINT NOT NULL DEFAULT 0,
    PRIMARY KEY (shop_id, metric_date)
);
