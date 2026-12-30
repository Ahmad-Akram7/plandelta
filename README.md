# PlanDelta

PlanDelta is an evidence-backed construction drawing revision intelligence project. It is designed to compare drawing revisions, review detected changes, verify measurements, and trace confirmed impacts to BOQ items.

## Current status

The repository contains a React upload workspace connected to a Rust API backed by PostgreSQL, plus an isolated geometry benchmark. PDF intake, page-level text extraction, normalized vector-path extraction, and local browser PDF page preview are implemented. A local page-level visual comparison identifies candidate pixel-change regions and applies bounded translation, rotation, and uniform-scale registration. Saved comparisons are browser-local. Measurement, BOQ impact, authentication, and server-side review persistence remain unimplemented.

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
