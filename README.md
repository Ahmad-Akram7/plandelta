# PlanDelta

PlanDelta is an evidence-backed construction drawing revision intelligence project. The intended workflow is to compare drawing revisions, review detected changes, verify measurements, and trace confirmed impacts to BOQ items.

## Current status

This repository currently contains the isolated Rust-language evaluation experiment. It is not yet the PlanDelta application or a production-ready drawing comparison system.

- [Rust region-matching benchmark](experiments/rust-region-benchmark/README.md)

## Engineering principles

- A detected visual difference is a candidate change, not an engineering approval.
- Quantities and cost impacts require explicit measurement evidence and human confirmation.
- Original drawings and comparison evidence must remain traceable.
- Experimental components must not become production dependencies until they pass correctness, performance, and integration checks.

## Planned application direction

The planned application stack is TypeScript for the interface, Rust for the core backend and processing pipeline, and PostgreSQL for project and revision data. Python remains a reference and tooling option where it materially simplifies validation or interoperability.
