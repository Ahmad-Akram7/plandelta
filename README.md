# PlanDelta

PlanDelta is an evidence-backed construction drawing revision intelligence project. It is designed to compare drawing revisions, review detected changes, verify measurements, and trace confirmed impacts to BOQ items.

## Current status

The repository contains the first Rust API milestone and an isolated geometry benchmark. The API currently provides a health endpoint and bounded PDF intake; it does not yet parse drawings or compare revisions.

- [Rust backend](backend/README.md)
- [Rust region-matching benchmark](experiments/rust-region-benchmark/README.md)

## Run the backend

Install stable Rust, then run:

```sh
cargo run -p plandelta-backend
```

The API listens on `127.0.0.1:3000` by default. See the backend README for environment variables and the upload contract.

## Engineering principles

- A detected visual difference is a candidate change, not an engineering approval.
- Quantities and cost impacts require explicit measurement evidence and human confirmation.
- Original drawings and comparison evidence must remain traceable.
- Experimental components must not become production dependencies until they pass correctness, performance, and integration checks.

## Planned application direction

TypeScript for the interface, Rust for the core backend and processing pipeline, and PostgreSQL for project and revision data. Python remains a reference and tooling option where it materially simplifies validation or interoperability.
