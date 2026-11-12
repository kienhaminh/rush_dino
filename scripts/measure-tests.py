#!/usr/bin/env python3
"""Time Cargo tests without taking ownership of Cargo's test execution."""

import argparse
import json
import os
import re
import subprocess
import sys
import time
from pathlib import Path


HEADING = re.compile(r"^\s*(Running|Doc-tests)\s+(.+)$")
RESULT = re.compile(r"^test result: \w+\. (\d+) passed; (\d+) failed; (\d+) ignored")
ANSI = re.compile(r"\x1b\[[0-9;]*m")


def test_results(log):
    targets = []
    unscoped_summaries = 0
    with log.open(errors="replace") as source:
        for line in source:
            line = ANSI.sub("", line.rstrip())
            heading = HEADING.match(line)
            if heading:
                targets.append({"target": line.strip(), "result": None})
            result = RESULT.match(line)
            if result:
                if not targets:
                    unscoped_summaries += 1
                    continue
                # Nested libtest children print summaries before their parent's final one.
                targets[-1]["result"] = dict(zip(
                    ("pass", "fail", "ignored"), map(int, result.groups())
                ))
    totals = {
        key: sum(target["result"][key] for target in targets if target["result"] is not None)
        for key in ("pass", "fail", "ignored")
    }
    return {
        **totals,
        "targets": targets,
        "has_test_summary": any(target["result"] is not None for target in targets),
        "missing_summaries": [target["target"] for target in targets if target["result"] is None],
        "unscoped_summaries": unscoped_summaries,
    }


def timed_cargo(args, log):
    start = time.perf_counter()
    with log.open("wb") as output:
        try:
            env = os.environ.copy()
            env.pop("RUSHDINO_ARTIFACT_LEASE", None)
            rc = subprocess.run(["cargo", *args], stdout=output, stderr=subprocess.STDOUT,
                                env=env).returncode
        except OSError as error:
            output.write(f"could not launch cargo: {error}\n".encode())
            rc = 127 if isinstance(error, FileNotFoundError) else 126
    return {"command": ["cargo", *args], "secs": time.perf_counter() - start,
            "rc": rc, "log": str(log)}


def main():
    parser = argparse.ArgumentParser(
        description=__doc__,
        usage="%(prog)s label [--out-dir DIR] [--compile-first] [-- test CARGO_ARGS...]",
    )
    parser.add_argument("label")
    parser.add_argument("--out-dir", type=Path, default=Path(".measure-out"))
    parser.add_argument("--compile-first", action="store_true")
    argv = sys.argv[1:]
    boundary = argv.index("--") if "--" in argv else len(argv)
    options = parser.parse_args(argv[:boundary])
    args = argv[boundary + 1:] or ["test", "--workspace", "--no-fail-fast"]
    if args[0] != "test":
        parser.error("Cargo arguments must start with test")
    if not options.label or Path(options.label).name != options.label or options.label in (".", ".."):
        parser.error("label must be a filename, not a path")

    options.out_dir.mkdir(parents=True, exist_ok=True)
    log = options.out_dir / f"{options.label}.log"
    summary = {
        "label": options.label, "command": ["cargo", *args], "compile": None,
        "secs": None, "rc": 0, "log": None,
        "pass": 0, "fail": 0, "ignored": 0, "targets": [],
        "has_test_summary": False, "missing_summaries": [], "unscoped_summaries": 0,
    }
    if options.compile_first:
        build_args = args[:args.index("--")] if "--" in args else args[:]
        if "--no-run" not in build_args:
            build_args.append("--no-run")
        summary["compile"] = timed_cargo(
            build_args, options.out_dir / f"{options.label}-compile.log"
        )
        summary["rc"] = summary["compile"]["rc"]
    if summary["rc"] == 0:
        summary.update(timed_cargo(args, log))
        summary.update(test_results(log))

    evidence = json.dumps(summary, indent=2) + "\n"
    (options.out_dir / f"{options.label}.json").write_text(evidence)
    print(evidence, end="")
    rc = summary["rc"]
    return rc if rc >= 0 else 128 - rc


if __name__ == "__main__":
    if os.environ.get("RUSHDINO_ARTIFACT_LEASE") != str(os.getppid()):
        os.execv(str(Path(__file__).with_name("prune-target.sh")),
                 ["prune-target.sh", "run", sys.executable, str(Path(__file__).resolve()), *sys.argv[1:]])
    sys.exit(main())
