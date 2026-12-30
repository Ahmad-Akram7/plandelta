CREATE TABLE comparison_sessions (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    organization_id UUID NOT NULL REFERENCES organizations(id) ON DELETE RESTRICT,
    title TEXT NOT NULL CHECK (length(trim(title)) BETWEEN 1 AND 300),
    page_number INTEGER NOT NULL CHECK (page_number > 0),
    page_count INTEGER NOT NULL CHECK (page_count >= page_number),
    width INTEGER NOT NULL CHECK (width > 0),
    height INTEGER NOT NULL CHECK (height > 0),
    changed_percent DOUBLE PRECISION NOT NULL CHECK (
        changed_percent >= 0 AND changed_percent <= 100
        AND changed_percent <> 'Infinity'::DOUBLE PRECISION
        AND changed_percent <> 'NaN'::DOUBLE PRECISION
    ),
    alignment_x INTEGER NOT NULL,
    alignment_y INTEGER NOT NULL,
    registration_improvement DOUBLE PRECISION NOT NULL CHECK (
        registration_improvement >= 0 AND registration_improvement <= 100
        AND registration_improvement <> 'Infinity'::DOUBLE PRECISION
        AND registration_improvement <> 'NaN'::DOUBLE PRECISION
    ),
    registration_scale DOUBLE PRECISION NOT NULL CHECK (
        registration_scale > 0 AND registration_scale < 10
        AND registration_scale <> 'Infinity'::DOUBLE PRECISION
        AND registration_scale <> 'NaN'::DOUBLE PRECISION
    ),
    registration_rotation_degrees DOUBLE PRECISION NOT NULL CHECK (
        registration_rotation_degrees > -360 AND registration_rotation_degrees < 360
        AND registration_rotation_degrees <> 'Infinity'::DOUBLE PRECISION
        AND registration_rotation_degrees <> 'NaN'::DOUBLE PRECISION
    ),
    created_by_api_key_id UUID REFERENCES api_keys(id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX comparison_sessions_org_created_idx
    ON comparison_sessions (organization_id, created_at DESC);

CREATE TABLE comparison_candidates (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    session_id UUID NOT NULL REFERENCES comparison_sessions(id) ON DELETE RESTRICT,
    candidate_key TEXT NOT NULL CHECK (length(trim(candidate_key)) BETWEEN 1 AND 100),
    x INTEGER NOT NULL CHECK (x >= 0),
    y INTEGER NOT NULL CHECK (y >= 0),
    width INTEGER NOT NULL CHECK (width > 0),
    height INTEGER NOT NULL CHECK (height > 0),
    UNIQUE (session_id, candidate_key)
);

CREATE INDEX comparison_candidates_session_idx
    ON comparison_candidates (session_id);

CREATE TABLE comparison_candidate_reviews (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    session_id UUID NOT NULL REFERENCES comparison_sessions(id) ON DELETE RESTRICT,
    candidate_id UUID NOT NULL REFERENCES comparison_candidates(id) ON DELETE RESTRICT,
    actor_api_key_id UUID REFERENCES api_keys(id) ON DELETE SET NULL,
    status TEXT NOT NULL CHECK (status IN ('pending', 'confirmed', 'rejected')),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX comparison_candidate_reviews_latest_idx
    ON comparison_candidate_reviews (candidate_id, created_at DESC, id DESC);

CREATE OR REPLACE FUNCTION prevent_comparison_audit_mutation()
RETURNS TRIGGER AS $$
BEGIN
    RAISE EXCEPTION 'comparison audit records are append-only';
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER comparison_sessions_no_update_delete
BEFORE UPDATE OR DELETE ON comparison_sessions
FOR EACH ROW EXECUTE FUNCTION prevent_comparison_audit_mutation();

CREATE TRIGGER comparison_candidates_no_update_delete
BEFORE UPDATE OR DELETE ON comparison_candidates
FOR EACH ROW EXECUTE FUNCTION prevent_comparison_audit_mutation();

CREATE TRIGGER comparison_candidate_reviews_no_update_delete
BEFORE UPDATE OR DELETE ON comparison_candidate_reviews
FOR EACH ROW EXECUTE FUNCTION prevent_comparison_audit_mutation();
