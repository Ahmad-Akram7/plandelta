#!/usr/bin/env python3
"""Reference implementation and process-level benchmark for PlanDelta's Blood POC."""

from __future__ import annotations

import argparse
import statistics
import subprocess
import sys
import time
from dataclasses import dataclass
from pathlib import Path


@dataclass(frozen=True, slots=True)
class Rect:
    x: int
    y: int
    w: int
    h: int


def make_rect(index: int, seed: int) -> Rect:
    return Rect(
        x=(index * 37 + seed * 13) % 2048,
        y=(index * 53 + seed * 7) % 2048,
        w=20 + (index * 11) % 180,
        h=20 + (index * 17) % 180,
    )


def intersection_over_union(a: Rect, b: Rect) -> int:
    left = max(a.x, b.x)
    top = max(a.y, b.y)
    right = min(a.x + a.w, b.x + b.w)
    bottom = min(a.y + a.h, b.y + b.h)
    intersection = max(0, right - left) * max(0, bottom - top)
    union = a.w * a.h + b.w * b.h - intersection
    return 0 if union == 0 else intersection * 1_000_000 // union


def benchmark_score() -> int:
    total = 0
    for _ in range(4):
        old_regions = [make_rect(i, 11) for i in range(320)]
        revised_regions = [make_rect(i, 29) for i in range(320)]
        for old_region in old_regions:
            total += max(
                intersection_over_union(old_region, candidate)
                for candidate in revised_regions
            )
    return total


def worker() -> int:
    print(f"checksum={benchmark_score()}")
    return 0


def timed_runs(command: list[str], runs: int) -> tuple[list[float], int]:
    durations: list[float] = []
    checksum: int | None = None
    for _ in range(runs):
        started = time.perf_counter()
        result = subprocess.run(command, check=True, capture_output=True, text=True)
        durations.append(time.perf_counter() - started)
        line = next(
            (line for line in result.stdout.splitlines() if line.startswith("checksum=")),
            None,
        )
        if line is None:
            raise RuntimeError(f"No checksum found in output from: {' '.join(command)}")
        current = int(line.partition("=")[2])
        if checksum is not None and current != checksum:
            raise RuntimeError("Checksum changed between repeated runs")
        checksum = current
    assert checksum is not None
    return durations, checksum


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--blood-bin", type=Path, help="Path to the compiled Blood executable")
    parser.add_argument("--runs", type=int, default=7)
    parser.add_argument("--worker", action="store_true", help=argparse.SUPPRESS)
    args = parser.parse_args()

    if args.worker:
        return worker()
    if args.runs < 3:
        parser.error("--runs must be at least 3 to report a useful median")
    if args.blood_bin is None or not args.blood_bin.is_file():
        parser.error("provide an existing compiled executable with --blood-bin")

    python_command = [sys.executable, str(Path(__file__).resolve()), "--worker"]
    blood_command = [str(args.blood_bin.resolve())]
    python_times, python_checksum = timed_runs(python_command, args.runs)
    blood_times, blood_checksum = timed_runs(blood_command, args.runs)

    if python_checksum != blood_checksum:
        raise SystemExit(
            f"CORRECTNESS FAILURE: Python={python_checksum}, Blood={blood_checksum}"
        )

    python_median = statistics.median(python_times)
    blood_median = statistics.median(blood_times)
    speedup = python_median / blood_median if blood_median else float("inf")
    print("Correctness: PASS (matching checksums)")
    print(f"Checksum: {python_checksum}")
    print(f"Python median process time: {python_median * 1000:.3f} ms")
    print(f"Blood median process time:  {blood_median * 1000:.3f} ms")
    print(f"Observed process-level speedup: {speedup:.2f}x")
    print("Note: timings include process startup; they are not isolated kernel timings.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
