# PlanDelta

PlanDelta is an evidence-backed construction drawing revision intelligence project. It is designed to compare drawing revisions, review detected changes, verify measurements, and trace confirmed impacts to BOQ items.

## Current status

The repository contains a React upload workspace connected to a Rust API backed by PostgreSQL, plus an isolated geometry benchmark. PDF intake, page-level text extraction, normalized vector-path extraction, calibrated path measurements, project BOQ item definitions, manually mapped revision takeoffs, and revision-to-revision quantity deltas are implemented. A local page-level visual comparison identifies candidate pixel-change regions and applies bounded translation, rotation, and uniform-scale registration. Saved visual comparisons remain browser-local. Authentication, tenant isolation, server-side visual review persistence, and automatic BOQ classification remain unimplemented. Explicit BOQ rate schedules and indicative revision cost deltas are available through the backend API.

- [Frontend](frontend/README.md)
- [Rust backend](backend/README.md)
- [Rust region-matching benchmark](experiments/rust-region-benchmark/README.md)

## Run locally

Start Postgres:

```sh
docker compose up -d postgres
```

Start the API in one terminal:

```sh
cargo run -p plandelta-backend
```

Start the frontend in another:

```sh
cd frontend
npm install
npm run dev
```

Open the Vite URL printed in the terminal. The development server proxies API requests to `127.0.0.1:3000`.

## Engineering principles

- A detected visual difference is a candidate change, not an engineering approval.
- Quantities and cost impacts require explicit measurement evidence and human confirmation.
- Original drawings and comparison evidence must remain traceable.
- Experimental components must not become production dependencies until they pass correctness, performance, and integration checks.

## Planned application direction

TypeScript and React for the interface, Rust for the core backend and processing pipeline, and PostgreSQL for project and revision data. Python remains a reference and tooling option where it materially simplifies validation or interoperability.


### PDF geometry API

The backend exposes `POST /api/v1/pdf/geometry` for limited vector path extraction.
Path coordinates are transformed into CropBox-relative, top-left page space,
with page rotations of 0, 90, 180 or 270 degrees applied. Values are in PDF
points. Cubic curve operators `c`, `v`, and `y` are normalized to cubic segments.
The response reports path/graphics operators whose clipping, paint, stroke, color,
or XObject semantics are not represented. Form XObjects are not traversed, so
this is not a complete page-geometry inventory and must not be treated as a
complete vector diff or measurement source.


### PDF text extraction API

The backend exposes `POST /api/v1/pdf/text` for page-level text extraction.
It uses lopdf's inherited page-resource and font-encoding support. Each page
reports decoded chunks separately from undecodable chunks. The current lopdf
0.38 implementation does not traverse Form XObjects. Text coordinates, bounding
boxes, and quantity measurements are not provided by this endpoint.


### Limited vector path comparison

The backend exposes `POST /api/v1/pdf/vector-diff`. Send two multipart PDF
fields named `previous` and `current`. The endpoint compares extracted path
sequences on corresponding pages, matching identical path signatures after
rounding coordinates to 0.1 PDF-point bins. It reports added, removed, and
unchanged paths plus unsupported-operator coverage from both revisions.

The comparison rejects different page counts, page ordering, page rotations,
or materially different normalized page dimensions. A moved or reshaped path
is represented as a removal plus an addition; this phase does not perform
geometric registration or infer semantic object identity. Coverage remains
partial: Form XObjects and unsupported clipping, stroke, color, and other
graphics semantics are not compared. This is a candidate-change inventory,
not engineering approval or a measurement/BOQ result.


### Calibrated geometry measurements

The backend exposes `POST /api/v1/pdf/measurements`. Submit one multipart
PDF field named `file` plus `units_per_pdf_point`, `unit`, and
`scale_uncertainty_percent`. The scale factor is explicit user calibration:
the number of selected drawing units represented by one PDF point. Supported
unit labels are `mm`, `cm`, `m`, `in`, and `ft`.

The response reports extracted straight-path lengths and closed single-subpath
polygon areas, with propagated scale uncertainty. Curves are not measured;
open or compound paths do not receive area values. This does not interpret
stroke width, fill rules, clipping, symbols, text, or Form XObjects. Results
are candidate geometric quantities only, not certified measurements or BOQ.


### BOQ mapping and revision quantity deltas

The API supports project-scoped BOQ item definitions and manually assigned measurement paths. Create items with `POST /api/v1/projects/{project_id}/boq-items`, then create an immutable-by-API takeoff for a stored revision with `POST /api/v1/projects/{project_id}/revisions/{revision_id}/takeoffs`. Each assignment identifies a page, extracted path index, BOQ item, and either `length` or `area`. The server measures the stored source PDF using the supplied calibration and converts compatible units before saving the takeoff.

Compare two takeoffs from earlier and later revisions of the same drawing with `POST /api/v1/quantity-delta`. A quantity delta is returned only when an item is mapped in both takeoffs; a missing mapping is explicitly marked and is never interpreted as zero. Delta uncertainty is the conservative sum of the two takeoff uncertainties.

Supported BOQ units are `mm`, `cm`, `m`, `in`, `ft`, and their squared area units (`mm2`, `cm2`, `m2`, `in2`, `ft2`). Only explicitly assigned supported path geometry is included. Geometry coverage remains partial, and the result is not a certified takeoff, engineering approval, or cost impact. No rates or monetary values are inferred.


### Explicit BOQ rates and indicative cost impact

Add a rate to a BOQ item with `POST /api/v1/projects/{project_id}/boq-items/{boq_item_id}/rates`. Supply an uppercase three-letter currency code, an integer rate in the currency's minor unit per the BOQ item's declared unit, an effective date, and a source/quotation reference. Rates are effective-dated; the API does not infer or update rates. A second rate for the same item, currency, and effective date is rejected.

Calculate a revision cost impact with `POST /api/v1/cost-impact`, supplying previous/current takeoff IDs, currency, and an as-of date. The service uses the latest explicit rate effective on or before that date. Rows with missing quantity mappings or missing rates return null cost values and an explicit status; they are never treated as zero. Cost values are returned in minor currency units and remain estimates, not certified valuations, financial loss, invoices, or payment entitlements. Rate uncertainty, taxes, escalation, waste, and commercial terms are not included.


### API access

The backend requires a bearer API key for all API routes except the health check. Set `PLANDELTA_BOOTSTRAP_API_KEY` as a deployment secret (32–256 characters) before startup. Keys are stored as SHA-256 hashes, can be revoked, and are returned only once when created. The current authentication phase provides an organization context but does not yet enforce project-level tenant isolation; this is not yet a multi-tenant production deployment.


### Organizations and tenant boundaries

The API uses organization-bound bearer API keys. The initial administrator key is supplied through the `PLANDELTA_BOOTSTRAP_API_KEY` deployment secret. The bootstrap administrator can provision organizations; each new organization receives a one-time API key. Projects and their drawing revisions, BOQ items, takeoffs, rates, and cost-impact queries are scoped to the authenticated organization. The browser workspace accepts the organization key in its header field. Use HTTPS and a secret manager for all production keys.

Authentication is API-key based, not user login or SSO. Fine-grained roles, project-level permissions, rate limiting, and tamper-evident audit logging remain future work.


### Multi-tenant access

Organizations are provisioned by the bootstrap administrator API key. Each organization receives a separate API key, and project/drawing/revision/BOQ/takeoff/rate/cost-impact queries are filtered through the authenticated organization. Existing project records are migrated into the initial default organization. The browser accepts the bearer key in the header and keeps it in page memory only.

The bootstrap key must be supplied as the `PLANDELTA_BOOTSTRAP_API_KEY` deployment secret. Authentication uses API keys, not end-user accounts or SSO. HTTPS, secret management, and operational controls are required in production.


### Persistent comparison review

Authenticated organizations can save comparison metadata and candidate-region geometry to the backend. Confirm, reject, and reset actions are appended as review events with the acting API key and timestamp. Comparison sessions, candidates, and review history are organization-scoped and database triggers reject normal update/delete attempts. Browser-local preview images are not uploaded; the audit record stores metadata and candidate coordinates only.


### Geometry extraction safeguards

Vector geometry extraction now rejects malformed path operand counts, non-finite path coordinates, line/curve commands without a current point, and unbalanced graphics-state save/restore operations. This tightens parser correctness; it does not add Form XObject traversal, clipping reconstruction, stroke semantics, text, or symbol extraction.


### Production safeguards

Revision uploads are streamed to server storage with a 25 MiB per-file limit rather than buffered fully in application memory. The API exposes `/ready` for database readiness, request IDs, basic response security headers, explicit CORS origin allowlisting, and graceful shutdown. Configure `PLANDELTA_ALLOWED_ORIGINS` as a comma-separated list of exact frontend origins. An empty value disables cross-origin access.
