# PlanDelta backend

A small Rust HTTP service for the first application milestone.

## Requirements

- Rust stable and Cargo
- PostgreSQL 13+ reachable at `DATABASE_URL` (migrations run automatically on
  startup)

## Run

Start Postgres (or point `DATABASE_URL` at your own instance):

```sh
docker compose up -d postgres
```

From the repository root:

```sh
cargo run -p plandelta-backend
```

The service listens on `127.0.0.1:3000` by default and stores uploads in
`data/uploads`. Override these values with:

- `PLANDELTA_BIND`: listen address, for example `127.0.0.1:3000`
- `PLANDELTA_UPLOAD_DIR`: upload directory
- `DATABASE_URL`: Postgres connection string, defaults to
  `postgres://postgres:postgres@localhost:5432/plandelta`

## Data model

- `projects`: top-level container, auto-created as `Default` the first time a
  drawing is uploaded without an explicit project.
- `drawings`: a named drawing within a project.
- `revisions`: one uploaded PDF per drawing, numbered sequentially
  (`revision_number`), each with its own stored file.

## API

- `GET /health`: service health.
- `POST /api/v1/projects`: JSON body `{"name": "..."}`, creates a project.
- `GET /api/v1/projects`: list projects.
- `POST /api/v1/projects/:project_id/drawings`: JSON body `{"name": "..."}`,
  creates a drawing under that project.
- `GET /api/v1/projects/:project_id/drawings`: list drawings in a project.
- `POST /api/v1/drawings`: multipart upload (field `file`) that auto-creates a
  drawing, under the `Default` project, with the uploaded file as revision 1.
  Kept for compatibility with the single-step upload workspace.
- `POST /api/v1/drawings/:drawing_id/revisions`: multipart upload (field
  `file`) that adds the next revision to an existing drawing.
- `GET /api/v1/drawings/:drawing_id/revisions`: list a drawing's revisions in
  order.

Every upload endpoint applies the same checks: the filename must end in
`.pdf`, the PDF header must occur within the first 1024 bytes, and the file
must not exceed 25 MiB. Successful uploads return HTTP 201 with the revision's
ID, drawing ID, revision number, original filename, byte count, and
`uploaded_unprocessed` status. Files are stored under a server-generated UUID
filename; the supplied filename is never used as a path.

## PDF inspection, geometry, and text

- `POST /api/v1/pdf/inspect`: page metadata and decoded content-stream operators.
- `POST /api/v1/pdf/geometry`: limited extracted path geometry in a normalized page coordinate system, plus unsupported geometry-semantics metadata.
- `POST /api/v1/pdf/text`: decoded page-stream text chunks grouped by page, with undecodable chunks reported separately.
- `POST /api/v1/pdf/vector-diff`: compares extracted path signatures between two PDF revisions. Multipart fields are `previous` and `current`.
- `POST /api/v1/pdf/measurements`: reports calibrated straight-path lengths and eligible closed polygon areas. Multipart fields are `file`, `units_per_pdf_point`, `unit`, and `scale_uncertainty_percent`.

All three endpoints accept one multipart PDF field named `file`. Text extraction reports `no_text` when no text can be extracted; this does not prove the page is visually blank. Scanned pages, text converted to vector outlines, and text inside Form XObjects are not extracted by the current lopdf 0.38 implementation.

## Vector PDF inspection

```sh
curl -X POST http://127.0.0.1:3000/api/v1/pdf/inspect \
  -F 'file=@drawing.pdf'
```

The inspection endpoint parses PDF page dictionaries and decoded content streams.
It returns page boxes, rotation, and content-stream operators with their raw
operands. Path/graphics and text operators are tagged separately. String
operands are returned as hexadecimal bytes; font decoding and glyph-to-Unicode
mapping are not performed.

Geometry coordinates are transformed into CropBox-relative, top-left page space
in PDF points. The extractor normalizes the `c`, `v`, and `y` cubic Bézier path
operators. Each geometry page also returns `unsupported_geometry_operators`
(the distinct operators not represented in the extracted geometry) and
`unsupported_geometry_operator_count` (their total occurrences). This currently
includes clipping, stroke/style, color, shading, and `Do` XObject invocation
semantics. Form XObjects are not traversed, so paths inside them are absent.
The response is therefore a partial geometry inventory, not a complete vector
diff or a reliable measurement system. Inspection, geometry, and text extraction
cap documents at 500 pages and 100,000 decoded page-content operators.

## Current limits and security

PlanDelta implements PDF inspection, partial vector geometry extraction, text extraction,
page-level vector comparison, calibrated straight-path and eligible polygon
measurements, BOQ takeoffs, quantity deltas, explicit BOQ rates, and indicative
cost-impact calculations. It also implements bearer API-key authentication,
organization-scoped project data, server-persisted comparison sessions, and
append-only comparison review events.

A PDF header check is only a format sanity check; it does not establish that a
file is valid, safe to render, or free of malicious content. Parsing untrusted
PDFs expands the attack surface. Page, operator, and upload-size limits are
defensive bounds, not a malware scanner or a complete parser sandbox.


### Vector path comparison

Example:

```sh
curl -X POST http://127.0.0.1:3000/api/v1/pdf/vector-diff \
  -F 'previous=@revision-a.pdf' \
  -F 'current=@revision-b.pdf'
```

The response lists added, removed, and unchanged path counts per page, along
with unsupported-operator inventories for both inputs. Paths match only when
their paint operator and ordered segment sequence match after coordinates are
rounded to 0.1 PDF-point bins. Page count, page order, rotation, and normalized
dimensions must agree. A moved or reshaped path appears as one removal and one
addition. This is not a geometric registration algorithm.

The result always declares geometry coverage as partial. Form XObjects are not
traversed, and clipping, stroke, color, shading, and other unsupported graphics
semantics are not compared. Treat results as candidate changes requiring
drawing review, not as engineering approval, measurements, or BOQ quantities.
Each PDF is limited to 25 MiB; the request accepts two PDFs.


## Calibrated geometry measurements

Example:

```sh
curl -X POST http://127.0.0.1:3000/api/v1/pdf/measurements \
  -F 'file=@drawing.pdf' \
  -F 'units_per_pdf_point=0.5' \
  -F 'unit=m' \
  -F 'scale_uncertainty_percent=2'
```

`units_per_pdf_point` is an explicit calibration supplied by the caller:
the number of selected real-world units represented by one PDF point.
Supported unit labels are `mm`, `cm`, `m`, `in`, and `ft`. The API
rejects non-positive or non-finite scale factors and uncertainty outside
0–100 percent.

Straight path lengths are scaled linearly. Scale uncertainty is propagated
as a first-order relative uncertainty for length and twice that relative
uncertainty for area. Areas are returned only for a single closed path made
of straight segments. Curved paths are not measured; open and compound paths
do not receive area values. Compound paths are excluded because hole and fill
rule semantics are not resolved.

The extractor does not interpret stroke width, fill rules, clipping, symbols,
text, or Form XObjects. Measurements describe extracted path geometry only.
They are not certified dimensions, engineering approval, or BOQ quantities;
verify the scale calibration and the source drawing before relying on them.


## BOQ items and quantity takeoffs

The migration `0002_boq_quantity_ledger.sql` adds project-scoped BOQ items, revision takeoff headers, and per-path takeoff lines. The API endpoints are:

- `POST /api/v1/projects/{project_id}/boq-items`: create a BOQ item with `code`, `description`, and `unit`.
- `GET /api/v1/projects/{project_id}/boq-items`: list the project's BOQ items.
- `POST /api/v1/projects/{project_id}/revisions/{revision_id}/takeoffs`: create a saved takeoff for a stored revision.
- `GET /api/v1/takeoffs/{takeoff_id}`: retrieve a saved takeoff and its path-level lines.
- `POST /api/v1/quantity-delta`: compare two saved takeoffs from successive revisions of the same drawing.

Create a BOQ item:

```sh
curl -X POST http://127.0.0.1:3000/api/v1/projects/PROJECT_ID/boq-items \
  -H 'content-type: application/json' \
  -d '{"code":"CONC-01","description":"Concrete in strip footing","unit":"m2"}'
```

The example uses an area unit because the current geometry engine measures only path lengths and eligible planar areas; it does not measure volume.

Create a takeoff by assigning supported measured paths:

```sh
curl -X POST http://127.0.0.1:3000/api/v1/projects/PROJECT_ID/revisions/REVISION_ID/takeoffs \
  -H 'content-type: application/json' \
  -d '{
    "units_per_pdf_point": 0.5,
    "unit": "m",
    "scale_uncertainty_percent": 2,
    "assignments": [
      {"page_number":1,"path_index":3,"boq_item_id":"BOQ_ITEM_UUID","measurement_kind":"length"}
    ]
  }'
```

Compare two saved takeoffs:

```sh
curl -X POST http://127.0.0.1:3000/api/v1/quantity-delta \
  -H 'content-type: application/json' \
  -d '{"previous_takeoff_id":"TAKEOFF_UUID_1","current_takeoff_id":"TAKEOFF_UUID_2"}'
```

A BOQ item must be mapped in both takeoffs before a delta is calculated. A missing mapping is returned with a status and null delta; it is never assumed to mean zero quantity. Compatible length and area units are converted to the BOQ item's declared unit. Uncertainty for a revision delta is conservatively summed across the two takeoffs.

Takeoffs have no update or delete endpoint. Organization ownership and API-key authorization are enforced by the backend. The separate comparison-review ledger is protected by database triggers against ordinary update/delete operations, but it is not cryptographically tamper-proof and remains subject to database-superuser access. Only manually assigned extracted path geometry is included. Form XObjects, clipping, stroke width, symbols, text, curved-path measurements, and drawing semantics remain outside the supported measurement coverage. Do not treat the outputs as certified quantities, engineering approval, or monetary impact.


## BOQ rates and indicative revision cost impact

Create an effective-dated explicit rate:

```sh
curl -X POST http://127.0.0.1:3000/api/v1/projects/PROJECT_ID/boq-items/BOQ_ITEM_ID/rates \
  -H 'content-type: application/json' \
  -d '{"currency":"USD","rate_minor_units":1250,"effective_from":"2026-12-30","source":"Approved schedule of rates, reference SOR-001"}'
```

`rate_minor_units` is an integer in the currency's minor unit per one unit of the BOQ item (for example, 1250 means 12.50 in a two-decimal currency). Rates are unique by BOQ item, currency, and effective date. The rate source is required. The API does not infer rates or convert currencies.

Calculate an indicative revision cost delta:

```sh
curl -X POST http://127.0.0.1:3000/api/v1/cost-impact \
  -H 'content-type: application/json' \
  -d '{"previous_takeoff_id":"TAKEOFF_UUID_1","current_takeoff_id":"TAKEOFF_UUID_2","currency":"USD","as_of_date":"2026-12-30"}'
```

For each BOQ item, the service selects the latest rate in the requested currency effective on or before the as-of date. Missing takeoff mappings and missing rates return null monetary values with explicit statuses. Cost delta equals quantity delta multiplied by the selected rate; cost uncertainty equals quantity uncertainty multiplied by the same rate. Results are in minor currency units. Rate uncertainty, taxes, escalation, waste, currency conversion, and contractual terms are excluded. These are indicative estimates, not certified valuations, financial loss, invoices, or payment entitlements.


## API key authentication

The API now requires an `Authorization: Bearer <api-key>` header for every application route except the public `GET /health` liveness and `GET /ready` database-readiness checks. Configure `PLANDELTA_BOOTSTRAP_API_KEY` before starting the service. It must contain 32–256 characters; it is hashed with SHA-256 and only the hash is stored. Do not commit the bootstrap key or place it in frontend source code.

Create an additional key for the authenticated organization:

```sh
curl -X POST http://127.0.0.1:3000/api/v1/api-keys \
  -H "Authorization: Bearer $PLANDELTA_BOOTSTRAP_API_KEY" \
  -H 'content-type: application/json' \
  -d '{"label":"Estimator workstation"}'
```

The response contains the new secret once. Store it in a secret manager; it cannot be retrieved later. Revoke a key with:

```sh
curl -X DELETE http://127.0.0.1:3000/api/v1/api-keys/API_KEY_UUID \
  -H "Authorization: Bearer $PLANDELTA_BOOTSTRAP_API_KEY"
```

Keys are organization-bound and revocable. Project, drawing, revision, BOQ, takeoff, rate, cost-impact, and comparison-review operations are scoped to the authenticated organization. This is API-key authentication rather than end-user login or SSO; fine-grained roles, project-level permissions, rate limiting, and automated key rotation are not implemented.


## Organization provisioning and tenant isolation

The bootstrap API key is an administrator key for the initial organization. Use it to create an organization and its first non-administrator key:

```sh
curl -X POST http://127.0.0.1:3000/api/v1/organizations \
  -H "Authorization: Bearer $PLANDELTA_BOOTSTRAP_API_KEY" \
  -H 'content-type: application/json' \
  -d '{"name":"Example Engineering"}'
```

The response includes the new organization's API key once. Save it securely. Organization API keys can create and revoke additional keys for their own organization; only the bootstrap administrator key can provision organizations.

Projects are assigned to an organization. Drawing, revision, BOQ, takeoff, rate, and cost-impact operations are scoped through the authenticated organization. Cross-organization IDs return not-found responses. The original project rows are assigned to the initial default organization by migration. The browser workspace accepts an API key in its header field and sends it only in bearer authorization headers; the key is held in memory for the current page session.

This is API-key authentication, not user identity or enterprise SSO. It does not yet provide role-based project permissions, key expiry/rotation policy, request rate limiting, or tamper-evident audit logging. The API key must be transported over HTTPS in production.


## Tenant isolation implementation

Migration `0005_project_tenant_isolation.sql` assigns existing projects to the initial organization and adds organization ownership. All persisted project workflows scope access through the organization resolved from the bearer API key: projects, drawings, revisions, BOQ items, takeoffs, rates, and cost-impact calculations. IDs belonging to another organization return not-found responses. The default project is created independently per organization under a transaction-scoped advisory lock.

The bootstrap administrator key can create organizations at `POST /api/v1/organizations`. Organization keys can create and revoke additional keys but cannot provision organizations. The browser workspace accepts a key in its header input and sends it as an authorization header. Keys are held in page memory only.

This does not provide SSO, user accounts, fine-grained role-based access, key expiry/rotation policy, rate limiting, or tamper-evident audit logging.


## Persistent comparison review API

Create a server-side audit record:

```sh
curl -X POST http://127.0.0.1:3000/api/v1/comparison-sessions \
  -H "Authorization: Bearer $PLANDELTA_API_KEY" \
  -H 'content-type: application/json' \
  -d '{
    "title":"Structural plan revision · Page 1",
    "page_number":1,
    "page_count":8,
    "width":1600,
    "height":1200,
    "changed_percent":0.42,
    "alignment_x":2,
    "alignment_y":-1,
    "registration_improvement":7.3,
    "registration_scale":1.0,
    "registration_rotation_degrees":0.0,
    "candidates":[
      {"candidate_key":"p1-r1","x":120,"y":200,"width":80,"height":60,"status":"pending"}
    ]
  }'
```

List sessions with `GET /api/v1/comparison-sessions`, retrieve a session and its latest candidate statuses with `GET /api/v1/comparison-sessions/{session_id}`, and append a review decision with `POST /api/v1/comparison-sessions/{session_id}/candidates/{candidate_key}/reviews` using `{"status":"confirmed"}`, `{"status":"rejected"}`, or `{"status":"pending"}` (reset).

Session metadata, candidate geometry, and review events are append-only through database triggers. Each review event records its timestamp and acting API key. Candidate status is the latest appended event; prior decisions remain queryable in the database. Original PDFs and rendered preview images are not stored by this feature. This is an application-level append-only record, not a cryptographically tamper-proof or independently notarized audit ledger.


## Geometry extraction validation

The vector path parser validates the operand arity and finiteness of supported path-construction operators, rejects line/curve commands without a current point, and rejects unbalanced graphics-state `q`/`Q` operations. Coordinates are checked again after page-space normalization to prevent non-finite geometry from entering vector comparison or takeoff workflows.

Form XObject traversal remains unsupported and is reported through the unsupported-operator inventory. Clipping paths, stroke width/cap/join, paint colors, text, symbols, and complete rendering semantics are still not reconstructed. The parser's supported geometry must not be interpreted as complete PDF drawing coverage.


## Production hardening

- Revision uploads to `POST /api/v1/drawings` and `POST /api/v1/drawings/{drawing_id}/revisions` stream multipart file chunks directly to disk. The service enforces the 25 MiB per-file limit, validates the PDF header from the first 1024 bytes, and removes partial files on stream/write/validation failures. PDF inspection and extraction endpoints still buffer bounded files because the parser consumes byte slices.
- `GET /ready` executes a database query and returns success only when PostgreSQL is reachable. `GET /health` remains a process liveness endpoint.
- Every response receives an `x-request-id`, `x-content-type-options: nosniff`, `referrer-policy: no-referrer`, and `cache-control: no-store`. Request logs include the request ID, method, path, and status.
- Configure `PLANDELTA_ALLOWED_ORIGINS` with comma-separated exact origins, for example `https://ahmad-akram7.github.io,http://localhost:5173`. No wildcard origin is enabled. CORS allows GET, POST, DELETE, and OPTIONS, plus Authorization and Content-Type headers.
- The server handles Ctrl+C and SIGTERM with graceful shutdown.

Still required before broad production exposure: TLS termination, secret-manager integration, rate limiting, backup/restore drills, object storage and retention policy, monitoring/alerting, security testing, and an external identity/SSO option. Do not expose the API over plaintext HTTP.


## Organizations and comparison audit API

The bootstrap administrator key is supplied through PLANDELTA_BOOTSTRAP_API_KEY. Use it to provision an organization with POST /api/v1/organizations. The response includes the new organization's initial API key once; store it securely. All project and business-data routes require a bearer key and are scoped to that key's organization. The browser workspace accepts the key in page memory; do not put it in a public frontend environment variable.

Comparison audit endpoints:

- POST /api/v1/comparison-sessions: persist comparison metadata and candidate regions.
- GET /api/v1/comparison-sessions: list sessions for the authenticated organization.
- GET /api/v1/comparison-sessions/{session_id}: retrieve a session and its review history.
- POST /api/v1/comparison-sessions/{session_id}/candidates/{candidate_key}/reviews: append a review event.

Database triggers reject updates and deletes to comparison sessions, candidates, and review events. This is application/database-level append-only protection, not cryptographic notarization; a database superuser can still alter the database. Source PDFs and rendered previews are not stored in this audit ledger.

## Production deployment

The root Dockerfile builds a minimal runtime image for the Rust API. compose.production.yaml runs the API and PostgreSQL with persistent volumes. Create a deployment environment file from .env.production.example and set:

- DATABASE_URL: PostgreSQL connection string; URL-encode special characters in credentials.
- PLANDELTA_BOOTSTRAP_API_KEY: unique secret with 32–256 characters.
- PLANDELTA_ALLOWED_ORIGINS: comma-separated exact HTTPS browser origins.
- POSTGRES_USER, POSTGRES_PASSWORD, and POSTGRES_DB: database bootstrap settings.
- PLANDELTA_PORT: optional host loopback port (default 3000).

Run:

```sh
docker compose --env-file .env.production -f compose.production.yaml up -d --build
curl -fsS http://127.0.0.1:3000/ready

PLANDELTA_API_URL=https://api.example.com \
PLANDELTA_API_KEY=your-organization-key \
PLANDELTA_ALLOWED_ORIGIN=https://your-frontend.example \
bash scripts/smoke-test-production.sh
```

The Compose template binds the API to host loopback for a host-level TLS reverse proxy. It does not provision a domain, certificate, firewall, managed database, secret manager, backup system, object storage, or monitoring. Before handling confidential drawings, configure HTTPS, restrict network access, establish tested database and upload-volume backups, define retention, and perform an independent security review. The PostgreSQL service is not published on a host port by the production template.