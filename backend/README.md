# PlanDelta backend

A small Rust HTTP service for the first application milestone.

## Requirements

- Rust stable and Cargo

## Run

From the repository root:

```sh
cargo run -p plandelta-backend
```

The service listens on `127.0.0.1:3000` by default and stores uploads in
`data/uploads`. Override these values with:

- `PLANDELTA_BIND`: listen address, for example `127.0.0.1:3000`
- `PLANDELTA_UPLOAD_DIR`: upload directory

## API

- `GET /health`: service health.
- `POST /api/v1/drawings`: multipart upload with exactly one file field named
  `file`. The filename must end in `.pdf`, the PDF header must occur within
  the first 1024 bytes, and the file must not exceed 25 MiB.

Successful uploads return HTTP 201 with a generated ID, original filename,
byte count, and `uploaded_unprocessed` status. Files are stored under a
server-generated UUID filename; the supplied filename is never used as a path.

## Current limits

This is an intake endpoint, not a PDF parser or drawing comparison engine.
A PDF header check is only a format sanity check; it does not prove that a PDF
is valid, safe to render, or free of malicious content. Authentication,
organization isolation, database records, malware scanning, and PDF
normalization are not implemented. Keep this service on a trusted local
network until those controls exist. Do not upload confidential drawings to
an exposed instance.
