CREATE TABLE boq_item_rates (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    boq_item_id UUID NOT NULL REFERENCES boq_items(id) ON DELETE CASCADE,
    currency CHAR(3) NOT NULL CHECK (currency ~ '^[A-Z]{3}$'),
    rate_minor_units BIGINT NOT NULL CHECK (rate_minor_units >= 0),
    effective_from DATE NOT NULL,
    source TEXT NOT NULL CHECK (length(trim(source)) BETWEEN 1 AND 500),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (boq_item_id, currency, effective_from)
);

CREATE INDEX boq_item_rates_lookup_idx
    ON boq_item_rates (boq_item_id, currency, effective_from DESC);
