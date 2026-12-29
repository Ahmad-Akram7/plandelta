# Rust region-matching benchmark

This experiment compares a Python reference implementation with a dependency-free Rust implementation of one narrow operation relevant to drawing revision analysis: for each old rectangular change region, find the revised region with the highest intersection-over-union (IoU) score.

It is deliberately isolated. It does not parse PDFs, detect image differences, use OpenCV, or make engineering decisions.

## Requirements

- Python 3.10+
- Rust stable toolchain with Cargo

## Run

From this directory:

    cargo test
    cargo build --release
    python -m unittest -v
    python benchmark.py --rust-bin target/release/plandelta-region-benchmark

On Windows PowerShell:

    cargo test
    cargo build --release
    python -m unittest -v
    python .\benchmark.py --rust-bin .\target\release\plandelta-region-benchmark.exe

The harness runs both implementations in separate processes, repeats each run seven times by default, checks that their checksums match, and reports median process wall-clock time. Use at least three runs; the default is seven.

**Measurement limitation:** process startup is included in both timings. This is an end-to-end executable comparison, not a pure function-level microbenchmark. Do not use the reported ratio as a production performance claim.

## Workload and correctness

- 320 old rectangular regions and 320 revised regions.
- Four identical passes over deterministic generated inputs.
- Integer IoU scores scaled to millionths, avoiding floating-point rounding differences.
- Each old region contributes its best IoU score against all revised regions.
- Python reference checksum: 244074480.
- Rust must produce the same checksum before any timing comparison is accepted.

## Decision gate

Only consider integrating Rust if all of the following hold:

1. `cargo test` succeeds.
2. Python and Rust checksums match exactly.
3. Repeated measurements show a material improvement after accounting for process-startup overhead; if necessary, add an in-process benchmark before deciding.
4. The component can be called reliably from the existing Python service without making deployment or debugging materially harder.

Otherwise, keep the Python implementation. This is an experiment, not a production dependency by default.
