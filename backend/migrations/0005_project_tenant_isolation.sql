ALTER TABLE api_keys
    ADD COLUMN is_admin BOOLEAN NOT NULL DEFAULT FALSE;

ALTER TABLE projects
    ADD COLUMN organization_id UUID REFERENCES organizations(id);

UPDATE projects
SET organization_id = '00000000-0000-0000-0000-000000000001'
WHERE organization_id IS NULL;

ALTER TABLE projects
    ALTER COLUMN organization_id SET NOT NULL;

CREATE INDEX projects_organization_id_idx ON projects (organization_id);

CREATE UNIQUE INDEX projects_org_name_unique_idx ON projects (organization_id, name);

