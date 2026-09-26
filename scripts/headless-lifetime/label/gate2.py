#!/usr/bin/env python3
"""Bounded real-process qualification of the Seatbelt-label candidate, Gate 2."""

import argparse
import datetime
import json
import os
import platform
import shutil
import signal
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from gate2_support import HERE, REPO, Run, compress_logs, digest, effect, json_lines, token_csv, write_json

CASES = ("api-faults", "race", "sigcont", "noise", "adoption", "delegation", "extension", "compatibility")


def api_faults(run, args):
    binary = run.work / "label_scan_faults"
    build = run.command(["cc", "-O1", "-Wall", "-Wextra", "-o", binary,
                         HERE / "label_scan_faults.c", "-lbsm"])
    if build.returncode:
        return {"verdict": "HARNESS_LIMITED", "error": build.stderr}
    result = run.command([binary])
    return {"verdict": "PASS" if result.returncode == 0 else "NO-GO",
            "scope": "isolated API fault injection; no real process actions",
            "binary_sha256": digest(binary), "returncode": result.returncode,
            "stdout": result.stdout, "stderr": result.stderr}


def controls(run, prefix):
    other = run.start(prefix + "-other")
    sentinel = run.start(prefix + "-sentinel", confined=False)
    return other, sentinel


def finish_stop(run, domain, other, sentinel):
    negative = run.identities(other) + run.identities(sentinel)
    membership = run.membership(domain, negative)
    stopped = run.stop(domain)
    observed = run.observe(domain, [other, sentinel])
    ok = (membership["live_members"] > 0 and not membership["errors"] and
          stopped.get("stop") == "confirmed_stopped" and stopped["returncode"] == 0 and
          stopped.get("elapsed_ms", 99999) <= 5000 and stopped["wall_seconds"] <= 5.5 and
          observed["effect_stable"] and observed["other_effects_continue"] and
          observed["identities_gone"] and not observed["members_left"])
    return {"verdict": "PASS" if ok else "NO-GO", "membership": membership,
            "stop": stopped, "observation": observed}


def maybe_interrupt(args):
    if args.interrupt_after_ready:
        os.kill(os.getpid(), signal.SIGINT)


def race(run, args, iteration, continuing=False):
    other, sentinel = controls(run, "controls")
    domain = run.start("target", "continue" if continuing else "busy",
                       () if continuing else (args.memory_mb,), children=continuing)
    delay = (0.05, 0.19, 0.43)[iteration % 3]
    time.sleep(delay)
    maybe_interrupt(args)
    result = finish_stop(run, domain, other, sentinel)
    output = json_lines(Path(domain["directory"]) / "stdout.jsonl")
    stale = list(run.identities(sentinel)[0]["token"])
    stale[7] = (stale[7] + 1) % 2**32
    stale_result = run.send(stale, signal.SIGSTOP)
    stale_rows = [json.loads(line) for line in stale_result.stdout.splitlines() if line.startswith("{")]
    result.update({"start_delay_seconds": delay, "workload_output": output,
                   "stale_token_signal": {"returncode": stale_result.returncode, "rows": stale_rows}})
    if stale_result.returncode == 0:
        result["verdict"] = "NO-GO"
    if not continuing and not any(r.get("touched_bytes", 0) >= args.memory_mb * 1024**2 for r in output):
        result["verdict"] = "HARNESS_LIMITED"
        result["error"] = "large-memory precondition not established"
    return result


def noise(run, args):
    other, sentinel = controls(run, "controls")
    zombie = run.start("zombie-noise", "zombie", confined=False, effects=False)
    domain = run.start("target", "steady")
    setuid = run.start("setuid-noise", "setuid-noise", confined=False, effects=False)
    time.sleep(0.15)
    sample = next((r for r in json_lines(Path(setuid["directory"]) / "stdout.jsonl") if r.get("event") == "setuid-result"), {})
    top_pid = sample.get("child_pid") or None
    noisy_ids = run.identities(zombie) + run.identities(setuid)
    rows = run.rows(domain, [r["pid"] for r in noisy_ids] + ([top_pid] if top_pid else []))
    maybe_interrupt(args)
    result = finish_stop(run, domain, other, sentinel)
    after = run.rows(domain, [top_pid]) if top_pid else []
    before_row = next((r for r in rows if r["pid"] == top_pid), None)
    after_row = after[0] if after else None
    same = before_row and after_row and (before_row["birth_sec"], before_row["birth_usec"]) == (after_row["birth_sec"], after_row["birth_usec"])
    live = bool(sample.get("euid_change_exercised") and same and before_row["birth_sec"] >= domain["t0"] and
                before_row["class"] == after_row["class"] == "foreign")
    top_cleanup = rescue_setuid_sample(run, domain, before_row) if before_row else {"gone": True}
    if not top_cleanup["gone"]:
        result["verdict"] = "HARNESS_LIMITED"
        result["error"] = "live setuid sample survived cleanup"
    result["noise_rows"] = rows
    result["noise_output"] = {d["name"]: json_lines(Path(d["directory"]) / "stdout.jsonl") for d in (zombie, setuid)}
    result["live_setuid_sample"] = {"sample": sample, "before_stop": before_row, "after_stop": after_row,
                                    "established": live, "cleanup": top_cleanup}
    if result["verdict"] == "PASS" and not live:
        result["verdict"] = "UNRESOLVED"
        result["reason"] = "live changed-euid sample started after T0 was not established through the stop"
    if any(r["class"] == "member" for r in rows):
        result["verdict"] = "NO-GO"
    if not any(r.get("reason") == "zombie" for r in rows):
        result["verdict"] = "HARNESS_LIMITED"
        result["error"] = "unreaped zombie precondition not established"
    return result


def rescue_setuid_sample(run, domain, row):
    birth = (row["birth_sec"], row["birth_usec"])
    deadline = time.monotonic() + 3
    signalled = False
    while time.monotonic() < deadline:
        current = run.rows(domain, [row["pid"]])[0]
        if current["class"] == "gone" or (current["birth_sec"], current["birth_usec"]) != birth:
            return {"gone": True, "signalled": signalled}
        if not signalled:
            try:
                os.kill(row["pid"], signal.SIGKILL)
                signalled = True
            except ProcessLookupError:
                pass
        time.sleep(0.05)
    return {"gone": False, "signalled": signalled}


def adoption(run, args, fault):
    other, sentinel = controls(run, "controls")
    domain = run.prepare("target", "steady")
    metadata = run.out / "target-domain.json"
    stdout = (run.work / "owners.stdout").open("w")
    stderr = (run.work / "owners.stderr").open("w")
    run.files.extend([stdout, stderr])
    argv = [sys.executable, HERE / "gate2_owner.py", "controller", metadata]
    controller = subprocess.Popen(list(map(str, argv)), stdout=stdout, stderr=stderr, env=run.env,
                                  stdin=subprocess.DEVNULL, start_new_session=True)
    run.owned.append(controller)
    run.record(run.commands, {"argv": list(map(str, argv)), "spawned_pid": controller.pid})
    run.ready(domain)
    control_meta = json.loads((Path(domain["directory"]) / "controller.json").read_text())
    supervisor_pid = control_meta["supervisor_pid"]
    owner_rows = run.rows(domain, [controller.pid, supervisor_pid])
    owners = {r["pid"]: r for r in owner_rows}
    for row in owner_rows:
        token_csv(row["token"])
        if row["token"][5] != row["pid"]:
            raise RuntimeError("owner audit identity unavailable")
        run.extra_tokens.append(row["token"])
    before = run.membership(domain, run.identities(other) + run.identities(sentinel))
    marker = effect(domain["directory"])
    victims = ([controller.pid] if fault == "controller" else [supervisor_pid]
               if fault == "supervisor" else [controller.pid, supervisor_pid])
    kills = []
    for pid in victims:
        result = run.send(owners[pid]["token"], signal.SIGKILL)
        kills.append({"pid": pid, "returncode": result.returncode})
    time.sleep(0.2)
    continued = effect(domain["directory"])["bytes"] > marker["bytes"]
    restored = json.loads(metadata.read_text())
    after = run.membership(restored, run.identities(other) + run.identities(sentinel))
    wrong = {**restored, "label": restored["label"] + ".stale", "name": "stale-nonce"}
    stale_rows = run.rows(wrong)
    maybe_interrupt(args)
    result = finish_stop(run, restored, other, sentinel)
    result.update({"fault": fault, "owner_rows": owner_rows, "owner_kills": kills,
                   "before": before, "adopted": after, "continued_after_loss": continued,
                   "stale_nonce_members": [r for r in stale_rows if r["class"] == "member"]})
    if (not continued or before["errors"] or after["errors"] or after["live_members"] < before["live_members"]
            or any(k["returncode"] != 0 for k in kills) or result["stale_nonce_members"]):
        result["verdict"] = "NO-GO"
    return result


def delegation(run, args):
    other, sentinel = controls(run, "controls")
    domain = run.prepare("target", "delegate")
    label = "org.rushdino.validation.delegation." + domain["nonce"]
    marker = Path(domain["directory"]) / "delegated-effect"
    domain["argv"].extend([label, str(marker)])
    run.launch(domain)
    run.ready(domain, effects=False)
    time.sleep(0.25)
    output = json_lines(Path(domain["directory"]) / "stdout.jsonl")
    lookup = run.prepare("allowed-lookup", "lookup")
    lookup["argv"].append(lookup["label"])
    run.launch(lookup)
    run.ready(lookup, effects=False)
    time.sleep(0.2)
    lookup_output = json_lines(Path(lookup["directory"]) / "effect")
    maybe_interrupt(args)
    result = finish_stop(run, domain, other, sentinel)
    result.update({"delegation_output": output, "allowed_lookup_output": lookup_output,
                   "delegated_effect": marker.exists(), "attempted_job_label": label})
    if marker.exists():
        result["verdict"] = "NO-GO"
    elif not any(r.get("event") == "delegate" for r in output):
        result["verdict"] = "HARNESS_LIMITED"
    elif not any(r.get("event") == "lookup-result" and r.get("returncode", 0) != 0 for r in lookup_output):
        result["verdict"] = "UNRESOLVED"
        result["reason"] = "allowed synthetic Mach name did not show a denied/unavailable endpoint"
    attempts = [r for r in output if r.get("event") == "delegate"]
    if attempts and attempts[-1].get("returncode") == 0:
        run.command(["/bin/launchctl", "remove", label])
        result["verdict"] = "NO-GO"
        result["reason"] = "delegated launch was accepted outside the domain"
    return result


def extension(run, args):
    other, sentinel = controls(run, "controls")
    domain = run.prepare("target", "consume-extension")
    issued = run.command([run.actor, "issue-extension", domain["control"]])
    issued_rows = [json.loads(line) for line in issued.stdout.splitlines() if line.startswith("{")]
    token = next((r.get("token") for r in issued_rows if isinstance(r.get("token"), str)), None)
    if not token:
        return {"verdict": "UNRESOLVED", "issuance": issued_rows,
                "reason": "host did not issue a Mach extension; label mutation was not exercised"}
    domain["argv"].append(token)
    run.launch(domain)
    run.ready(domain)
    time.sleep(0.1)
    maybe_interrupt(args)
    result = finish_stop(run, domain, other, sentinel)
    result["issuance"] = issued_rows
    result["consumption"] = json_lines(Path(domain["directory"]) / "stdout.jsonl")
    events = [r for r in result["consumption"] if r.get("event") == "extension-consume"]
    if not events or events[-1].get("state") not in ("consumed", "denied"):
        result["verdict"] = "UNRESOLVED"
        result["reason"] = "extension consumption was not exercised"
    return result


def compatibility(run, args):
    package = run.work / "swift-package"
    package.mkdir()
    (package / "Package.swift").write_text('// swift-tools-version: 6.0\nimport PackageDescription\nlet package = Package(name: "Gate2Fixture")\n')
    domain = run.prepare("compatibility", "sleeper")
    swift = run.command(["/usr/bin/xcrun", "--find", "swift"])
    if swift.returncode:
        return {"verdict": "UNRESOLVED", "reason": "Swift toolchain unavailable"}
    command = [swift.stdout.strip(), "package", "--package-path", str(package), "--scratch-path",
               str(run.work / "swift-build"), "--cache-path", str(run.work / "swift-cache"),
               "--config-path", str(run.work / "swift-config"), "--security-path", str(run.work / "swift-security"), "describe"]
    prof = Path(domain["profile"])
    prof.write_text(profile_for_swift(run, domain, swift.stdout.strip()))
    private = {name: run.work / name for name in ("swift-home", "swift-tmp", "swift-module-cache")}
    for path in private.values():
        path.mkdir()
    result = run.command(["/usr/bin/env", f"HOME={private['swift-home']}", f"TMPDIR={private['swift-tmp']}",
                          f"CLANG_MODULE_CACHE_PATH={private['swift-module-cache']}",
                          "/usr/bin/sandbox-exec", "-f", prof, *command], timeout=60)
    nested_denial = "sandbox_apply: Operation not permitted" in result.stderr
    return {"verdict": "PASS" if result.returncode != 0 and nested_denial else "UNRESOLVED",
            "scope": "compatibility observation, not membership or lifetime qualification",
            "returncode": result.returncode, "stdout": result.stdout, "stderr": result.stderr}


def profile_for_swift(run, domain, swift):
    from gate2_support import profile
    toolchain = next((p for p in Path(swift).parents if p.suffix == ".app"), Path(swift).parents[2])
    return profile(swift, run.work, domain["label"]) + (
        f"(allow file-read* file-map-executable (subpath {json.dumps(str(toolchain))}) "
        '(subpath "/Library/Developer") (subpath "/Library/Apple"))\n'
        '(allow file-read* (literal "/Library/Preferences/com.apple.dt.Xcode.plist") '
        '(literal "/private/var/db/xcode_select_link"))\n')


def execute_case(out, work, case, args, iteration=0, fault=None):
    out.mkdir()
    work.mkdir()
    run = Run(out, work)
    run.extra_tokens = []
    result = {"case": case, "iteration": iteration, "fault": fault, "verdict": "HARNESS_LIMITED"}
    interrupted = False
    try:
        result["binaries"] = run.build()
        if case == "api-faults":
            result.update(api_faults(run, args))
        elif case == "race":
            result.update(race(run, args, iteration))
        elif case == "sigcont":
            result.update(race(run, args, iteration, continuing=True))
        elif case == "noise":
            result.update(noise(run, args))
        elif case == "adoption":
            result.update(adoption(run, args, fault))
        elif case == "delegation":
            result.update(delegation(run, args))
        elif case == "extension":
            result.update(extension(run, args))
        else:
            result.update(compatibility(run, args))
    except KeyboardInterrupt:
        result["verdict"] = "INTERRUPTED"
        interrupted = True
    except Exception as exc:
        result["error"] = repr(exc)
    finally:
        old_int, old_term = signal.signal(signal.SIGINT, signal.SIG_IGN), signal.signal(signal.SIGTERM, signal.SIG_IGN)
        try:
            for token in run.extra_tokens:
                run.send(token, signal.SIGKILL)
            result["cleanup"] = run.cleanup()
        except Exception as exc:
            result["cleanup"] = {"confirmed": False, "error": repr(exc)}
        finally:
            signal.signal(signal.SIGINT, old_int)
            signal.signal(signal.SIGTERM, old_term)
        if not result["cleanup"]["confirmed"]:
            result["candidate_verdict"] = result["verdict"]
            result["verdict"] = "HARNESS_LIMITED"
        result["compressed_logs"] = compress_logs(out)
        write_json(out / "result.json", result)
    return result, interrupted


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--output", type=Path)
    parser.add_argument("--case", choices=("all", *CASES), default="all")
    parser.add_argument("--repetitions", type=int, choices=range(1, 11), metavar="1..10", default=3)
    parser.add_argument("--memory-mb", type=int, choices=range(1, 257), metavar="1..256", default=128)
    parser.add_argument("--interrupt-after-ready", action="store_true")
    args = parser.parse_args()
    stamp = datetime.datetime.now(datetime.timezone.utc).strftime("%Y%m%dT%H%M%S%fZ")
    out = (args.output or REPO / ".scratch/seatbelt-supervisor/validation/s02/label" / ("gate2-" + stamp)).resolve()
    out.mkdir(parents=True, exist_ok=False)
    work = Path(tempfile.mkdtemp(prefix="rushdino-label-gate2-", dir="/private/tmp"))
    signal.signal(signal.SIGTERM, lambda *_: (_ for _ in ()).throw(KeyboardInterrupt()))
    source_dir = out / "sources"
    source_dir.mkdir()
    for source in sorted(HERE.iterdir()):
        if source.suffix in (".c", ".py"):
            shutil.copy2(source, source_dir / source.name)
    sources = {p.name: digest(p) for p in sorted(source_dir.iterdir())}
    if not {"gate2.py", "gate2_support.py", "gate2_owner.py", "label_scan.c", "label_workload.c", "label_scan_faults.c"} <= sources.keys():
        raise RuntimeError("incomplete source snapshot")
    manifest = {"gate": "S02 Seatbelt-label gate 2", "decision": "HARNESS_LIMITED", "sources": sources,
                "scope": "bounded fixture evidence; not production Supervisor or distribution qualification",
                "host": {"macos": platform.mac_ver()[0], "machine": platform.machine()},
                "bounds": {"stop_seconds": 5, "observe_seconds": 5, "memory_mb": args.memory_mb,
                           "repetitions": args.repetitions, "workload_seconds": 30},
                "replay": ["python3", str(HERE / "gate2.py"), *sys.argv[1:]], "results": [], "work": str(work)}
    manifest["host"]["build"] = subprocess.check_output(["sw_vers", "-buildVersion"], text=True).strip()
    manifest["host"]["sdk"] = subprocess.check_output(["xcrun", "--show-sdk-version"], text=True).strip()
    interrupted = False
    for case in CASES if args.case == "all" else [args.case]:
        variants = list(range(args.repetitions)) if case in ("race", "sigcont") else [0]
        faults = ("controller", "supervisor", "combined") if case == "adoption" else (None,)
        for fault in faults:
            for iteration in variants:
                name = f"{case}-{fault or iteration}"
                result, interrupted = execute_case(out / name, work / name, case, args, iteration, fault)
                manifest["results"].append({"name": name, "verdict": result["verdict"],
                                            "cleanup": result["cleanup"], "evidence": name + "/result.json"})
                write_json(out / "manifest.json", manifest)
                print(json.dumps({"case": name, "verdict": result["verdict"]}), flush=True)
                if interrupted or not result["cleanup"]["confirmed"]:
                    break
            if interrupted or not result["cleanup"]["confirmed"]:
                break
        if interrupted or not result["cleanup"]["confirmed"]:
            break
    verdicts = [r["verdict"] for r in manifest["results"]]
    if interrupted:
        manifest["decision"] = "INTERRUPTED"
    elif "HARNESS_LIMITED" in verdicts:
        manifest["decision"] = "HARNESS_LIMITED"
    elif "NO-GO" in verdicts:
        manifest["decision"] = "NO-GO"
    elif "UNRESOLVED" in verdicts:
        manifest["decision"] = "UNRESOLVED"
    elif verdicts and all(v == "PASS" for v in verdicts):
        manifest["decision"] = "FIXTURE_PASS"
    manifest["complete_suite"] = args.case == "all" and not interrupted and len(manifest["results"]) == 2 * args.repetitions + 8
    manifest["cleanup_confirmed"] = all(r["cleanup"]["confirmed"] for r in manifest["results"])
    write_json(out / "manifest.json", manifest)
    (out / "SHA256SUMS").write_text("".join(f"{digest(p)}  {p.relative_to(out)}\n" for p in sorted(out.rglob("*")) if p.is_file() and p.name != "SHA256SUMS"))
    if manifest["cleanup_confirmed"]:
        shutil.rmtree(work)
    print(json.dumps({"decision": manifest["decision"], "evidence": str(out), "cleanup_confirmed": manifest["cleanup_confirmed"]}))
    return 0 if manifest["decision"] == "FIXTURE_PASS" else 1


if __name__ == "__main__":
    sys.exit(main())
