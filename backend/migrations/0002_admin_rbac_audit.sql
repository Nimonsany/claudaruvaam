-- Phase 3 / 0002: admin, RBAC, audit and moderation foundations.

ALTER TABLE users ADD COLUMN IF NOT EXISTS status TEXT NOT NULL DEFAULT 'active';
ALTER TABLE users ADD COLUMN IF NOT EXISTS last_login_at TIMESTAMPTZ;
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_constraint WHERE conname = 'users_status_check') THEN
        ALTER TABLE users DROP CONSTRAINT users_status_check;
    END IF;
    ALTER TABLE users ADD CONSTRAINT users_status_check
        CHECK (status IN ('active', 'suspended'));
    IF EXISTS (SELECT 1 FROM pg_constraint WHERE conname = 'users_role_check') THEN
        ALTER TABLE users DROP CONSTRAINT users_role_check;
    END IF;
    ALTER TABLE users ADD CONSTRAINT users_role_check
        CHECK (role IN ('customer', 'seller', 'admin', 'support', 'finance', 'moderator', 'delivery_partner'));
END $$;

ALTER TABLE shops ADD COLUMN IF NOT EXISTS approved_at TIMESTAMPTZ;
ALTER TABLE shops ADD COLUMN IF NOT EXISTS approved_by BIGINT REFERENCES users(id) ON DELETE SET NULL;
ALTER TABLE shops ADD COLUMN IF NOT EXISTS rejection_reason TEXT;
ALTER TABLE shops ADD COLUMN IF NOT EXISTS vacation_mode BOOLEAN NOT NULL DEFAULT false;
ALTER TABLE shops ADD COLUMN IF NOT EXISTS vacation_message TEXT;
ALTER TABLE shops ALTER COLUMN status SET DEFAULT 'pending';
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_constraint WHERE conname = 'shops_status_check') THEN
        ALTER TABLE shops DROP CONSTRAINT shops_status_check;
    END IF;
    ALTER TABLE shops ADD CONSTRAINT shops_status_check
        CHECK (status IN ('pending', 'active', 'suspended', 'rejected'));
END $$;
-- Shops that existed before Phase 3 stay active; only new shops start pending.

ALTER TABLE categories ADD COLUMN IF NOT EXISTS parent_id BIGINT REFERENCES categories(id) ON DELETE SET NULL;
ALTER TABLE categories ADD COLUMN IF NOT EXISTS image_url TEXT;
ALTER TABLE categories ADD COLUMN IF NOT EXISTS sort_order INTEGER NOT NULL DEFAULT 0;
ALTER TABLE categories ADD COLUMN IF NOT EXISTS is_active BOOLEAN NOT NULL DEFAULT true;

CREATE TABLE IF NOT EXISTS audit_logs (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    actor_id BIGINT REFERENCES users(id) ON DELETE SET NULL,
    action TEXT NOT NULL,
    entity_type TEXT NOT NULL,
    entity_id BIGINT,
    before_data JSONB,
    after_data JSONB,
    metadata JSONB NOT NULL DEFAULT '{}'::jsonb,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS audit_logs_entity_idx ON audit_logs (entity_type, entity_id, created_at DESC);
CREATE INDEX IF NOT EXISTS audit_logs_actor_idx ON audit_logs (actor_id, created_at DESC);

CREATE TABLE IF NOT EXISTS moderation_actions (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    moderator_id BIGINT REFERENCES users(id) ON DELETE SET NULL,
    entity_type TEXT NOT NULL CHECK (entity_type IN ('shop', 'product', 'review', 'question', 'user')),
    entity_id BIGINT NOT NULL,
    action TEXT NOT NULL,
    reason TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS moderation_actions_entity_idx
    ON moderation_actions (entity_type, entity_id, created_at DESC);

CREATE TABLE IF NOT EXISTS admin_notes (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    author_id BIGINT REFERENCES users(id) ON DELETE SET NULL,
    entity_type TEXT NOT NULL,
    entity_id BIGINT NOT NULL,
    note TEXT NOT NULL CHECK (char_length(note) BETWEEN 1 AND 4000),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS admin_notes_entity_idx ON admin_notes (entity_type, entity_id, created_at DESC);

CREATE TABLE IF NOT EXISTS shop_verifications (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    shop_id BIGINT NOT NULL REFERENCES shops(id) ON DELETE CASCADE,
    document_type TEXT NOT NULL,
    document_url TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'verified', 'rejected')),
    reviewed_by BIGINT REFERENCES users(id) ON DELETE SET NULL,
    review_note TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS shop_verifications_shop_idx ON shop_verifications (shop_id, status);
DROP TRIGGER IF EXISTS shop_verifications_set_updated_at ON shop_verifications;
CREATE TRIGGER shop_verifications_set_updated_at BEFORE UPDATE ON shop_verifications
    FOR EACH ROW EXECUTE FUNCTION set_updated_at();
