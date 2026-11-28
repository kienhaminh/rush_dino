#!/usr/bin/env python3
"""Launch a local coding agent and capture its response and diagnostics.

Usage from the repository root:
  python3 scripts/delegate.py quota
  python3 scripts/delegate.py run --tool codex|agy --brief <file> [--tier fast|standard|hard]
    [--mode write|plan] [--cd <dir>] [--resume <session-id>] [--timeout <seconds>]
    [--out <dir>] [--model <id>] [--add-dir <dir>]... [--dry-run]
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
from collections.abc import Callable, Iterator, Sequence
from dataclasses import dataclass, field
from datetime import datetime
from pathlib import Path
from typing import Any

TIERS: dict[str, dict[str, tuple[str, str | None]]] = {
    "fast": {"codex": ("gpt-6.2-sol", "low"), "agy": ("gemini-4-hydrogen-low", None)},
    "standard": {"codex": ("gpt-6.2-sol", "high"), "agy": ("gemini-4-hydrogen-high", None)},
    "hard": {"codex": ("gpt-6.2-astra", "high"), "agy": ("gemini-4-hydrogen-xhigh", None)},
}
QUOTA_MARKERS = (
    "usage limit", "rate limit", "rate_limit", "quota", "resource_exhausted",
    "spend cap", "insufficient balance", "prepaid balance",
)
# Matched as a whole number so digits inside longer numbers in error pages do not count.
HTTP_TOO_MANY_REQUESTS = re.compile(r"(?<!\d)429(?!\d)")
WORKER_PREAMBLE = (
    "You are a delegated worker started by scripts/delegate.py. Do the task below directly, "
    "inside its file list. Do not run scripts/delegate.py, codex exec, or agy, and start no "
    "other agents. The lead owns service restarts, design-artifact synchronization, commits, "
    "and anything under ~/.rushdino or the Keychain; report those as remaining steps.\n\n"
)
EXIT_CODES = {"SUCCESS": 0, "QUOTA": 4, "TIMEOUT": 3, "ERROR": 1}
RATE_LIMITS_KEY = re.compile(r'"rate_limits"\s*:\s*')


@dataclass
class AgentResult:
    session_id: str = ""
    response: str = ""
    usage: dict[str, Any] | None = None
    errors: list[str] = field(default_factory=list)
    failed: bool = False
    finished_reason: str = ""


def build_codex_args(
    model: str,
    effort: str,
    mode: str,
    cd: Path,
    out: Path,
    *,
    resume: str | None = None,
    add_dirs: Sequence[Path] = (),
) -> list[str]:
    command = ["codex", "exec"]
    if resume:
        command.extend(["resume", resume])
    command.extend(["-m", model, "-c", f'model_reasoning_effort="{effort}"'])
    sandbox = "workspace-write" if mode == "write" else "read-only"
    if resume:
        # `codex exec resume` has no `-s`; set the sandbox by configuration key so a
        # resumed session never falls back to the host default.
        command.extend(["-c", f'sandbox_mode="{sandbox}"'])
    else:
        command.extend(["-s", sandbox, "-C", str(cd)])
        if mode == "write":
            for directory in add_dirs:
                command.extend(["--add-dir", str(directory)])
    command.extend(["--json", "-o", str(out / "last_message.txt"), "-"])
    return command


SANDBOX_EXEC = "/usr/bin/sandbox-exec"


def inside_fence(
    *,
    run: Callable[..., subprocess.CompletedProcess[str]] = subprocess.run,
    exists: Callable[[str], bool] = os.path.exists,
    platform: str = sys.platform,
) -> bool:
    """Whether this process runs inside a macOS sandbox that refuses a nested one.

    Only a refusal by `sandbox_apply` counts; anything else keeps Codex's own sandbox.
    """
    if platform != "darwin" or not exists(SANDBOX_EXEC):
        return False
    try:
        probe = run(
            [SANDBOX_EXEC, "-p", "(version 1)(allow default)", "/usr/bin/true"],
            capture_output=True, text=True, timeout=10, check=False,
        )
    except (OSError, subprocess.SubprocessError):
        return False
    return probe.returncode != 0 and "sandbox_apply" in (probe.stderr or "")


def codex_fence_error(inside: Callable[[], bool] = inside_fence) -> str | None:
    """Why Codex cannot start here, or None: its sandbox cannot nest inside RushDino's fence."""
    if not inside():
        return None
    return (
        "codex cannot run inside RushDino's write fence: its own sandbox cannot start there. "
        "Use --tool agy instead; Codex runs here only if the operator turns Sandbox off in Security settings."
    )


def build_agy_args(
    brief: str, model: str, mode: str, timeout: int, *, resume: str | None = None,
) -> list[str]:
    command = [
        "agy", "-p", brief, "--model", model,
        "--mode", "accept-edits" if mode == "write" else "plan",
        "--output-format", "json", "--print-timeout", f"{timeout}s",
    ]
    if resume:
        command.extend(["--conversation", resume])
    return command


def compose_prompt(brief: str) -> str:
    """Mark the session as a worker so the AGENTS.md lead rule does not apply to it."""
    return WORKER_PREAMBLE + brief


def classify_failure(text: str) -> str:
    folded = text.casefold()
    if any(marker in folded for marker in QUOTA_MARKERS) or HTTP_TOO_MANY_REQUESTS.search(folded):
        return "QUOTA"
    return "ERROR"


def json_objects(text: str) -> Iterator[dict[str, Any]]:
    for line in text.split("\n"):
        try:
            value = json.loads(line)
        except ValueError:
            continue
        if isinstance(value, dict):
            yield value


def parse_codex_events(text: str) -> AgentResult:
    result = AgentResult()
    for event in json_objects(text):
        event_type = event.get("type")
        if event_type == "thread.started" and isinstance(event.get("thread_id"), str):
            result.session_id = event["thread_id"]
        elif event_type == "turn.completed":
            usage = event.get("usage")
            result.usage = usage if isinstance(usage, dict) else None
            result.failed = False
        elif event_type in ("error", "turn.failed"):
            error = event.get("error")
            messages = (event.get("message"), error.get("message") if isinstance(error, dict) else None)
            for message in messages:
                if isinstance(message, str) and message.strip() and message not in result.errors:
                    result.errors.append(message)
            result.failed = True
    return result


def parse_agy_output(text: str) -> AgentResult:
    last = {}
    for value in json_objects(text):
        last = value
    result = AgentResult(failed=last.get("status") != "SUCCESS")
    if isinstance(last.get("conversation_id"), str):
        result.session_id = last["conversation_id"]
    if isinstance(last.get("response"), str):
        result.response = last["response"]
    if isinstance(last.get("usage"), dict):
        result.usage = last["usage"]
    if isinstance(last.get("finished_reason"), str):
        result.finished_reason = last["finished_reason"].strip()
    error = last.get("error")
    if isinstance(error, str):
        error = error.strip()
    if error:
        result.errors.append(error if isinstance(error, str) else json.dumps(error, ensure_ascii=False))
    return result


def parse_rate_limits(text: str) -> dict[str, Any] | None:
    offset = None
    for match in RATE_LIMITS_KEY.finditer(text):
        offset = match.end()
    if offset is None:
        return None
    try:
        value, _ = json.JSONDecoder().raw_decode(text, offset)
    except ValueError:
        return None
    return value if isinstance(value, dict) else None


def read_text(path: Path) -> str:
    return path.read_text(encoding="utf-8", errors="replace")


def find_rate_limits(sessions: Path) -> tuple[dict[str, Any], float] | None:
    candidates = []
    for path in sessions.glob("*/*/*/*.jsonl"):
        try:
            candidates.append((path.stat().st_mtime, path))
        except OSError:
            continue
    for modified_at, path in sorted(candidates, reverse=True)[:20]:
        try:
            limits = parse_rate_limits(read_text(path))
        except OSError:
            continue
        if limits is not None:
            return limits, modified_at
    return None


def local_iso(timestamp: object) -> str:
    if not isinstance(timestamp, (int, float)):
        return "unknown"
    try:
        return datetime.fromtimestamp(timestamp).astimezone().isoformat(timespec="seconds")
    except (OSError, OverflowError, ValueError):
        return "unknown"


def print_quota() -> None:
    reading = find_rate_limits(Path.home() / ".codex" / "sessions")
    if reading is None:
        print("CODEX: unknown")
    else:
        limits, modified_at = reading
        primary = limits.get("primary")
        if not isinstance(primary, dict):
            primary = {}
        age = max(0, int(time.time() - modified_at))
        print(f"CODEX: reading from {local_iso(modified_at)} ({age}s ago)")
        print(f"  primary.used_percent: {primary.get('used_percent', 'unknown')}")
        print(f"  primary.window_minutes: {primary.get('window_minutes', 'unknown')}")
        print(f"  primary.resets_at: {local_iso(primary.get('resets_at'))}")
        for key in ("plan_type", "rate_limit_reached_type"):
            value = limits.get(key, "unknown")
            print(f"  {key}: {'null' if value is None else value}")
    print("AGY: No offline quota reading. Exhaustion appears as STATUS: QUOTA from run.")


def resolve_status(
    result: AgentResult, returncode: int | None, stderr: str, timeout: int,
) -> tuple[str, str]:
    messages = list(result.errors)
    if not messages and returncode != 0 and stderr.strip():
        messages.append(stderr.strip())
    if result.finished_reason:
        messages.append(result.finished_reason)
    if returncode is None:
        messages.insert(0, f"Process timed out after {timeout} seconds.")
    if returncode is None or "timeout" in result.finished_reason.casefold():
        return "TIMEOUT", "\n".join(messages)
    if returncode == 0 and not result.failed:
        return "SUCCESS", ""
    if not messages:
        if returncode == 0:
            messages.append("Agent reported a failed or incomplete result.")
        else:
            messages.append(f"Process exited with code {returncode}.")
    error = "\n".join(messages)
    return classify_failure(error), error


def print_result(
    tool: str, model: str, out: Path | None, result: AgentResult, status: str, error: str,
) -> int:
    print(f"TOOL: {tool}")
    print(f"MODEL: {model}")
    print(f"SESSION_ID: {result.session_id}")
    print(f"STATUS: {status}")
    print(f"OUT_DIR: {out if out is not None else ''}")
    if tool == "agy" and result.session_id:
        plan = Path.home() / ".gemini" / "antigravity-cli" / "brain" / result.session_id / "implementation_plan.md"
        if plan.is_file():
            print(f"PLAN_FILE: {plan}")
    if status != "SUCCESS":
        print(f"ERROR: {error[:1500]}")
    print("--- RESPONSE ---")
    print(result.response, end="" if result.response.endswith("\n") else "\n")
    return EXIT_CODES[status]


def run_agent(args: argparse.Namespace, parser: argparse.ArgumentParser) -> int:
    try:
        brief = compose_prompt(args.brief.expanduser().read_text(encoding="utf-8"))
    except (OSError, ValueError) as exc:
        parser.error(f"cannot read brief {args.brief}: {exc}")
    if not args.dry_run and shutil.which(args.tool) is None:
        parser.error(f"{args.tool} is not on PATH")
    if args.timeout <= 0:
        parser.error("--timeout must be positive")
    if args.tool == "codex" and not args.dry_run and (blocked := codex_fence_error()):
        parser.error(blocked)

    model, effort = TIERS[args.tier][args.tool]
    if args.model is not None:
        model = args.model
    model_label = model if effort is None else f"{model} ({effort})"
    result = AgentResult()
    out = args.out
    try:
        cd = args.cd.expanduser().resolve()
        out = out.expanduser().resolve() if out is not None else Path(tempfile.mkdtemp(prefix="delegate-"))
        is_codex = effort is not None
        if is_codex:
            add_dirs = [path.expanduser().resolve() for path in args.add_dir]
            command = build_codex_args(model, effort, args.mode, cd, out, resume=args.resume, add_dirs=add_dirs)
        else:
            prompt = "<brief>" if args.dry_run else brief
            command = build_agy_args(prompt, model, args.mode, args.timeout, resume=args.resume)
        if args.dry_run:
            print("\n".join(command))
            return 0

        out.mkdir(parents=True, exist_ok=True)
        stdout_path = out / ("events.jsonl" if is_codex else "result.json")
        stderr_path = out / "stderr.txt"
        last_message = out / "last_message.txt"
        if is_codex:
            last_message.unlink(missing_ok=True)
        with stdout_path.open("wb") as stdout, stderr_path.open("wb") as stderr:
            try:
                process = subprocess.run(
                    command, cwd=None if is_codex else cd, timeout=args.timeout,
                    input=brief.encode("utf-8") if is_codex else None,
                    stdin=None if is_codex else subprocess.DEVNULL, stdout=stdout, stderr=stderr,
                )
                returncode = process.returncode
            except subprocess.TimeoutExpired:
                returncode = None
        if is_codex:
            result = parse_codex_events(read_text(stdout_path))
            if last_message.is_file():
                result.response = read_text(last_message)
        else:
            result = parse_agy_output(read_text(stdout_path))
        status, error = resolve_status(result, returncode, read_text(stderr_path), args.timeout)
    except (OSError, ValueError) as exc:
        status, error = "ERROR", str(exc)
    return print_result(args.tool, model_label, out, result, status, error)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("quota", help="Read locally cached quota information.")
    run = commands.add_parser("run", help="Run an agent and capture its output.")
    run.add_argument("--tool", choices=("codex", "agy"), required=True)
    run.add_argument("--tier", choices=TIERS, default="standard")
    run.add_argument("--mode", choices=("write", "plan"), default="write")
    run.add_argument("--brief", type=Path, required=True)
    run.add_argument("--cd", type=Path, default=Path.cwd())
    run.add_argument("--resume")
    run.add_argument("--timeout", type=int, default=1800)
    run.add_argument("--out", type=Path)
    run.add_argument("--model")
    run.add_argument(
        "--add-dir", type=Path, action="append", default=[],
        help="Extra directory a Codex write-mode worker may write to; repeatable.",
    )
    run.add_argument("--dry-run", action="store_true")

    args = parser.parse_args(argv)
    if args.command == "quota":
        print_quota()
        return 0
    return run_agent(args, run)


if __name__ == "__main__":
    raise SystemExit(main())
