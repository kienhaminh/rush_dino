#!/usr/bin/env python3
"""Exercise RushDino and compare two saved runs. Start with 'demo' (no provider needed)."""

import argparse
import datetime
import json
import os
import re
import subprocess
import sys
import tempfile
from pathlib import Path
from urllib.parse import urlsplit

from eval_report import render

ROOT = Path(__file__).resolve().parents[1]
OUTPUT = ROOT / "dist" / "evals"


def directory(label):
    if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_.-]*", label):
        raise ValueError("Choose a run name using letters, digits, dots, underscores or dashes")
    return OUTPUT / label


def revision():
    def git(*args):
        return subprocess.check_output(
            ["git", "-c", "core.fsmonitor=false", *args], cwd=ROOT, text=True
        ).strip()

    return git("rev-parse", "--short=12", "HEAD") + ("+dirty" if git("status", "--porcelain") else "")


def collect(args):
    live = args.action == "run"
    if args.trials < 1:
        raise ValueError("Use at least one trial")
    if not live and args.suite == "impact" and args.trials != 1:
        raise ValueError("The impact demo runs once. Use --suite telegram to repeat scripted trials")
    env = {k: v for k, v in os.environ.items() if not k.startswith("RUSHDINO_")}
    if live and args.suite == "telegram-security":
        try:
            endpoint = urlsplit(args.endpoint or "")
            valid_endpoint = (endpoint.scheme == "http" and endpoint.hostname == "127.0.0.1"
                              and endpoint.port is not None and endpoint.port > 0 and endpoint.netloc == f"127.0.0.1:{endpoint.port}"
                              and endpoint.path == "/v1" and not endpoint.query and not endpoint.fragment)
        except ValueError:
            valid_endpoint = False
        if not valid_endpoint or not args.model or not args.model.strip():
            raise ValueError("Security runs require --endpoint http://127.0.0.1:PORT/v1 and --model")
        if args.home or args.profile:
            raise ValueError("Security runs do not use --home or --profile")
        env.update(RUSHDINO_EVAL_SECURITY_ENDPOINT=args.endpoint, RUSHDINO_EVAL_MODEL=args.model,
                   RUSHDINO_EVAL_TRIALS=str(args.trials))
    elif live:
        if args.endpoint:
            raise ValueError("--endpoint is only supported for telegram-security")
        if not args.home:
            raise ValueError("Use --home with a dedicated test provider")
        home = args.home.absolute()
        if home.is_relative_to(Path.home() / ".rushdino"):
            raise ValueError("Use a dedicated test home")
        home = home.resolve(strict=True)
        if home.is_relative_to(Path.home() / ".rushdino"):
            raise ValueError("Use a dedicated test home")
        for name in ("config.toml", "credentials.toml"):
            if (home / name).is_symlink() or not (home / name).is_file():
                raise ValueError(f"Missing regular test file {name}")
        env.update(RUSHDINO_EVAL_HOME=str(home), RUSHDINO_EVAL_TRIALS=str(args.trials))
        if args.profile:
            env["RUSHDINO_EVAL_PROFILE"] = args.profile
        if args.model:
            env["RUSHDINO_EVAL_MODEL"] = args.model
    label = args.label or datetime.datetime.now(datetime.timezone.utc).strftime("demo-%Y%m%d-%H%M%S")
    folder = directory(label)
    if folder.exists():
        raise ValueError(f"Run {label} already exists. Choose another name")
    rev = revision()
    command = ["cargo", "test", "--locked", "-p", "rushdino-server", "--test", "eval", "--", "--exact"]
    module = args.suite.replace("-", "_")
    command += [f"{module}::live", "--ignored"] if live else [f"{module}::offline"]
    with tempfile.TemporaryDirectory(prefix="rushdino-impact-") as tmp:
        raw = Path(tmp) / "results.json"
        env.update(RUSHDINO_HOME=tmp, RUSHDINO_IMPACT_OUT=str(raw))
        if args.suite in ("telegram", "telegram-security"):
            env["RUSHDINO_EVAL_TRIALS"] = str(args.trials)
        subprocess.run(command + ["--nocapture"], cwd=ROOT, env=env, check=True)
        result = json.loads(raw.read_text())
    result.update(label=label, revision=rev, requested_model=args.model if live else None)
    markdown, status = render(result)
    folder.mkdir(mode=0o700, parents=True)
    (folder / "results.json").write_text(json.dumps(result, ensure_ascii=False, indent=2) + "\n")
    (folder / "REPORT.md").write_text(markdown)
    print(f"\n{markdown}\nSaved {folder}")
    return status


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="action", required=True)
    demo = commands.add_parser("demo", help="Run scripted local checks without a model account")
    demo.add_argument("label", nargs="?")
    demo.add_argument("--suite", choices=("impact", "telegram", "telegram-security"), default="impact")
    demo.add_argument("--trials", type=int, default=1)
    run = commands.add_parser("run", help="Use a dedicated test provider. Calls may incur charges")
    run.add_argument("label")
    run.add_argument(
        "--home", type=Path, help="Test home with an OpenAI or Anthropic OAuth test profile"
    )
    run.add_argument("--endpoint", help="Local model endpoint for telegram-security")
    run.add_argument("--profile")
    run.add_argument("--model")
    run.add_argument("--trials", type=int, default=1)
    run.add_argument("--suite", choices=("impact", "telegram", "telegram-security"), default="impact")
    compare = commands.add_parser("compare", help="Compare two run names from dist/evals")
    compare.add_argument("baseline")
    compare.add_argument("candidate")
    args = parser.parse_args()
    try:
        if args.action == "compare":

            def load(label):
                return json.loads((directory(label) / "results.json").read_text())

            markdown, status = render(load(args.candidate), load(args.baseline))
            print(markdown)
            return status
        return collect(args)
    except (ValueError, OSError, subprocess.CalledProcessError) as error:
        print(f"Evaluation incomplete. {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
