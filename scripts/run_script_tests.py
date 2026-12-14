#!/usr/bin/env python3
"""Run scripts/tests/test_*.py modules in parallel with bounded worker processes."""

from __future__ import annotations

import concurrent.futures
import io
import os
import sys
import time
import unittest
from pathlib import Path

TESTS_DIR = Path(__file__).resolve().parent / "tests"


def _run_module(module_name: str) -> tuple[str, int, int, bool, float, str]:
    t0 = time.monotonic()
    loader = unittest.TestLoader()
    suite = loader.discover(str(TESTS_DIR), pattern=f"{module_name}.py")
    buf = io.StringIO()
    runner = unittest.TextTestRunner(stream=buf, verbosity=1)
    result = runner.run(suite)
    dt = time.monotonic() - t0
    return (
        module_name,
        result.testsRun,
        len(result.skipped),
        result.wasSuccessful(),
        dt,
        buf.getvalue(),
    )


def _worker_count(module_count: int) -> int:
    raw = os.environ.get("RUSHDINO_SCRIPT_TEST_JOBS", "").strip()
    if raw:
        requested = max(1, int(raw))
    else:
        requested = min(4, max(2, (os.cpu_count() or 4) // 2))
    return max(1, min(requested, module_count))


def main() -> int:
    modules = sorted(p.stem for p in TESTS_DIR.glob("test_*.py"))
    if not modules:
        print("No script test modules found.", file=sys.stderr)
        return 1

    workers = _worker_count(len(modules))
    started = time.monotonic()
    total_tests = 0
    total_skipped = 0
    failed: list[tuple[str, float, str]] = []

    with concurrent.futures.ProcessPoolExecutor(max_workers=workers) as pool:
        for name, count, skipped, ok, dt, output in pool.map(_run_module, modules):
            total_tests += count
            total_skipped += skipped
            if not ok:
                failed.append((name, dt, output))

    elapsed = time.monotonic() - started
    for name, dt, output in failed:
        print(f"\n--- FAILED: {name} ({dt:.2f}s) ---")
        print(output, end="" if output.endswith("\n") else "\n")

    status = "OK" if not failed else "FAILED"
    print(
        f"Ran {total_tests} tests across {len(modules)} modules in {elapsed:.2f}s "
        f"({workers} workers): {status} (skipped={total_skipped})"
    )
    return 0 if not failed else 1


if __name__ == "__main__":
    sys.exit(main())
