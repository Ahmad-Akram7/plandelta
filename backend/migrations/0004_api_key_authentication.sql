CREATE TABLE organizations (
    id UUID PRIMARY KEY DEFAULT '00000000-0000-0000-0000-000000000001',
    name TEXT NOT NULL CHECK (length(trim(name)) BETWEEN 1 AND 200),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

INSERT INTO organizations (id, name)
VALUES ('00000000-0000-0000-0000-000000000001', 'Default organization')
ON CONFLICT (id) DO NOTHING;

CREATE TABLE api_keys (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    organization_id UUID NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    key_hash BYTEA NOT NULL UNIQUE CHECK (octet_length(key_hash) = 32),
    label TEXT NOT NULL CHECK (length(trim(label)) BETWEEN 1 AND 100),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    revoked_at TIMESTAMPTZ
);

CREATE INDEX api_keys_active_org_idx
    ON api_keys (organization_id, created_at DESC)
    WHERE revoked_at IS NULL;
