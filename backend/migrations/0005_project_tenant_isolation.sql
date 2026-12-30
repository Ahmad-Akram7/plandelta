ALTER TABLE api_keys
    ADD COLUMN is_admin BOOLEAN NOT NULL DEFAULT FALSE;

CREATE TABLE IF NOT EXISTS tenant_migration_marker (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    applied_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

ALTER TABLE projects
    ADD COLUMN organization_id UUID REFERENCES organizations(id);

UPDATE projects
SET organization_id = '00000000-0000-0000-0000-000000000001'
WHERE organization_id IS NULL;

ALTER TABLE projects
    ALTER COLUMN organization_id SET NOT NULL;

CREATE INDEX projects_organization_id_idx ON projects (organization_id);

CREATE INDEX projects_org_name_idx ON projects (organization_id, name);

INSERT INTO tenant_migration_marker (id) VALUES (1)
ON CONFLICT (id) DO NOTHING;
