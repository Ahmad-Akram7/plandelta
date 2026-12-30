CREATE TABLE boq_items (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    code TEXT NOT NULL CHECK (length(trim(code)) BETWEEN 1 AND 64),
    description TEXT NOT NULL CHECK (length(trim(description)) BETWEEN 1 AND 500),
    unit TEXT NOT NULL CHECK (unit IN ('mm', 'cm', 'm', 'in', 'ft', 'mm2', 'cm2', 'm2', 'in2', 'ft2')),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (project_id, code)
);

CREATE INDEX boq_items_project_id_idx ON boq_items(project_id);

CREATE TABLE quantity_takeoffs (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    revision_id UUID NOT NULL REFERENCES revisions(id) ON DELETE CASCADE,
    units_per_pdf_point DOUBLE PRECISION NOT NULL CHECK (units_per_pdf_point > 0 AND units_per_pdf_point < 'Infinity'::DOUBLE PRECISION),
    calibration_unit TEXT NOT NULL CHECK (calibration_unit IN ('mm', 'cm', 'm', 'in', 'ft')),
    scale_uncertainty_percent DOUBLE PRECISION NOT NULL CHECK (scale_uncertainty_percent BETWEEN 0 AND 100 AND scale_uncertainty_percent <= 100),
    geometry_coverage TEXT NOT NULL DEFAULT 'partial' CHECK (geometry_coverage = 'partial'),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX quantity_takeoffs_revision_id_idx ON quantity_takeoffs(revision_id);

CREATE TABLE quantity_takeoff_lines (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    takeoff_id UUID NOT NULL REFERENCES quantity_takeoffs(id) ON DELETE CASCADE,
    boq_item_id UUID NOT NULL REFERENCES boq_items(id),
    page_number INT NOT NULL CHECK (page_number > 0),
    path_index INT NOT NULL CHECK (path_index >= 0),
    measurement_kind TEXT NOT NULL CHECK (measurement_kind IN ('length', 'area')),
    quantity DOUBLE PRECISION NOT NULL CHECK (quantity >= 0 AND quantity < 'Infinity'::DOUBLE PRECISION),
    uncertainty DOUBLE PRECISION NOT NULL CHECK (uncertainty >= 0 AND uncertainty < 'Infinity'::DOUBLE PRECISION),
    unit TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (takeoff_id, page_number, path_index)
);

CREATE INDEX quantity_takeoff_lines_takeoff_id_idx ON quantity_takeoff_lines(takeoff_id);
CREATE INDEX quantity_takeoff_lines_boq_item_id_idx ON quantity_takeoff_lines(boq_item_id);
