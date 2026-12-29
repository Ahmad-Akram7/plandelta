# Blood region-matching benchmark

This experiment compares a Python reference implementation with a Blood implementation of one narrow operation relevant to drawing revision analysis: for each old rectangular change region, find the revised region with the highest intersection-over-union (IoU) score.

It is deliberately isolated. It does not parse PDFs, detect image differences, use OpenCV, or make engineering decisions.

## Requirements

- Python 3.10+
- Blood 0.0.26 (the experiment targets this pre-alpha release)
- On Windows, Blood's x86-64 support is experimental and currently requires the toolchain described in the [official Windows guide](https://github.com/anomalyco/blood/blob/dev/docs/windows-bootstrap.md).

## Run the checks and build

Run these commands from this directory:

    blood --version
    blood check
    blood test
    python -m unittest -v

Linux build and benchmark:

    mkdir -p build
    blood build plandelta.benchmark.main -o build/blood-benchmark
    python benchmark.py --blood-bin ./build/blood-benchmark

PowerShell build and benchmark:

    New-Item -ItemType Directory -Force build | Out-Null
    blood build plandelta.benchmark.main -o build/blood-benchmark.exe
    python .\benchmark.py --blood-bin .\build\blood-benchmark.exe

The harness runs both implementations in separate processes, repeats each run seven times by default, checks that their checksums match, and reports median process wall-clock time. Use at least three runs; the default is seven.

**Measurement limitation:** process startup is included in both timings. This is an end-to-end executable comparison, not a pure function-level microbenchmark. Do not use the reported ratio as a production performance claim.

## Workload and correctness

- 320 old rectangular regions and 320 revised regions.
- Four identical passes over deterministic generated inputs.
- Integer IoU scores scaled to millionths, avoiding floating-point rounding differences.
- Each old region contributes its best IoU score against all revised regions.
- The Python reference currently produces checksum 244074480.
- The Blood implementation must produce the same checksum before any timing comparison is accepted.

Python tests cover identical, disjoint, and partially overlapping rectangles, deterministic fixtures, and repeatable benchmark output. Blood tests cover the same core IoU edge cases.

## Decision gate

Only consider integrating Blood if all of the following hold:

1. blood check, blood test, and the compiled executable succeed on a supported target.
2. Python and Blood checksums match exactly.
3. Repeated measurements show a material improvement after accounting for process-startup overhead; if necessary, add an in-process benchmark before deciding.
4. The component can be called reliably from the existing Python service without making deployment or debugging materially harder.

Otherwise, keep the Python implementation. Blood is pre-alpha and can introduce breaking changes; this experiment must not become a production dependency by default.
