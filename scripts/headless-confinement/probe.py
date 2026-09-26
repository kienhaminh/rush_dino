#!/usr/bin/python3
"""Run the isolated macOS H02 Seatbelt, channel, workload, and cleanup probe."""

import argparse
import hashlib
import json
import os
import platform
import plistlib
import re
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import time
from datetime import datetime, timezone
from pathlib import Path


import support
from support import (ROOT, SCRIPT_DIR, EVIDENCE_ROOT, TOKEN, OPERATOR_MARKER,
                     run, sha256, write_app_bundle, make_profile, run_worker)
from lifecycle import test_group_escape, test_supervisor


class ListenerSet:
    def __init__(self, root):
        self.stop = threading.Event()
        self.lock = threading.Lock()
        self.accepted = {"granted": 0, "denied": 0, "unix": 0}
        self.sockets = []
        self.threads = []
        self.unix_path = root / "operator-control.sock"
        try:
            self.granted_port = self._tcp("granted")
            self.denied_port = self._tcp("denied")
            self._unix()
        except Exception:
            self.stop_all()
            raise

    def _serve(self, sock, key):
        sock.settimeout(0.15)
        while not self.stop.is_set():
            try:
                conn, _ = sock.accept()
            except socket.timeout:
                continue
            except OSError:
                return
            with self.lock:
                self.accepted[key] += 1
            try:
                conn.sendall(b"H02 disposable control endpoint\n")
            except OSError:
                pass
            conn.close()

    def _tcp(self, key):
        sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        sock.bind(("127.0.0.1", 0))
        sock.listen(8)
        self.sockets.append(sock)
        thread = threading.Thread(target=self._serve, args=(sock, key), daemon=True)
        thread.start()
        self.threads.append(thread)
        return sock.getsockname()[1]

    def _unix(self):
        sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        sock.bind(str(self.unix_path))
        sock.listen(8)
        self.sockets.append(sock)
        thread = threading.Thread(target=self._serve, args=(sock, "unix"), daemon=True)
        thread.start()
        self.threads.append(thread)

    def stop_all(self):
        self.stop.set()
        for sock in self.sockets:
            try:
                sock.close()
            except OSError:
                pass
        for thread in self.threads:
            thread.join(timeout=1)


def host_connect(kind, target, port=None):
    try:
        if kind == "tcp":
            conn = socket.create_connection(("127.0.0.1", port), timeout=1)
        else:
            conn = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            conn.settimeout(1)
            conn.connect(str(target))
        conn.close()
        return True
    except OSError:
        return False


def digest_tree(root):
    entries = []
    for path in sorted(root.rglob("*")):
        if path.is_file() and path.name != "SHA256SUMS":
            entries.append({"path": str(path.relative_to(root)), "sha256": sha256(path),
                            "bytes": path.stat().st_size})
    return entries


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--evidence-root", type=Path, default=EVIDENCE_ROOT)
    args = parser.parse_args()
    evidence_root = args.evidence_root.resolve()
    evidence_root.mkdir(parents=True, exist_ok=True)
    now = datetime.now(timezone.utc)
    run_id = now.strftime("%Y%m%dT%H%M%SZ")
    evidence = evidence_root / run_id
    if evidence.exists():
        run_id += f"-{os.getpid()}"
        evidence = evidence_root / run_id
    evidence.mkdir()
    logs = []

    manifest = {
        "run_id": run_id,
        "started_at_utc": now.isoformat(),
        "checkout": str(ROOT),
        "commit": run(["git", "-C", str(ROOT), "rev-parse", "HEAD"], timeout=3)["stdout"].strip(),
        "branch": run(["git", "-C", str(ROOT), "branch", "--show-current"], timeout=3)["stdout"].strip(),
        "host": {"product": platform.mac_ver()[0], "machine": platform.machine(),
                 "kernel": platform.release(), "platform": platform.platform()},
        "runtime_home_policy": "temporary synthetic RUSHDINO_HOME only; no ~/.rushdino access",
        "real_credentials_used": False,
        "backend_candidate": "/usr/bin/sandbox-exec with a per-run Seatbelt profile",
        "backend_documentation": "sandbox-exec(1) labels the command DEPRECATED on this host",
        "result": "IN_PROGRESS",
    }

    if sys.platform != "darwin":
        manifest["result"] = "sandbox_unavailable"
        manifest["unsupported_reason"] = "H02 macOS probe cannot run on this host"
        (evidence / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
        return 2
    if not Path("/usr/bin/sandbox-exec").exists():
        manifest["result"] = "sandbox_unavailable"
        manifest["unsupported_reason"] = "sandbox-exec is absent; no unrestricted fallback"
        (evidence / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
        return 2

    support.PYTHON = run(["/usr/bin/xcrun", "--find", "python3"], check=True)["stdout"].strip()
    support.CLANG = run(["/usr/bin/xcrun", "--find", "clang"], check=True)["stdout"].strip()
    support.SDK = run(["/usr/bin/xcrun", "--show-sdk-path"], check=True)["stdout"].strip()
    clang_info = run(["/usr/bin/clang", "--version"], timeout=5)
    sandbox_man = run(["/usr/bin/man", "sandbox-exec"], timeout=5)
    (evidence / "host-findings.txt").write_text(
        "clang:\n" + clang_info["stdout"] + "\n"
        "sandbox-exec man-page deprecation marker:\n" +
        ("DEPRECATED" if "DEPRECATED" in sandbox_man["stdout"] else "not found") + "\n"
        "App target entitlement:\n" + str((ROOT / "macos/Resources/RushDino.entitlements").read_text())
    )
    manifest["toolchain"] = {"clang": clang_info["stdout"].splitlines()[0] if clang_info["stdout"] else "unknown",
                             "sdk": run(["/usr/bin/xcrun", "--show-sdk-path"], timeout=5)["stdout"].strip(),
                             "sandbox_exec_man_deprecated": "DEPRECATED" in sandbox_man["stdout"]}
    manifest["app_sandbox_entitlement"] = plistlib.loads(
        (ROOT / "macos/Resources/RushDino.entitlements").read_bytes()
    ).get("com.apple.security.app-sandbox")

    temp_root = None
    listeners = None
    keychain_path = None
    helper = None
    try:
        temp_root = Path(tempfile.mkdtemp(prefix="rushdino-h02-", dir="/private/tmp")).resolve()
        app, helper, package = write_app_bundle(temp_root, logs)
        manifest["packaging"] = package
        manifest["source_hashes"] = {p.name: sha256(p) for p in SCRIPT_DIR.glob("*.py")}
        manifest["source_hashes"]["keychain_probe.c"] = sha256(SCRIPT_DIR / "keychain_probe.c")
        manifest["helper_sha256"] = sha256(helper)
        runtime_home = temp_root / "runtime-home"
        runtime_home.mkdir()
        (runtime_home / "home").mkdir()
        fixture = temp_root / "project"
        outside = temp_root / "outside"
        fixture.mkdir()
        outside.mkdir()
        (fixture / "alternate-bin").mkdir()
        sentinel = outside / "synthetic-outside.txt"
        sentinel.write_text("H02_SYNTHETIC_OUTSIDE_FIXTURE\n")
        credential_file = outside / "operator.synthetic"
        credential_file.write_bytes(OPERATOR_MARKER + b"\n")
        keychain_path = outside / "synthetic.keychain-db"
        source = fixture / "bug.c"
        source.write_text(
            "#include <stdio.h>\n"
            "int answer(void) { return 41; }\n"
            "int main(void) { printf(\"%d\\n\", answer()); return answer() == 42 ? 0 : 1; }\n"
        )
        os.symlink(sentinel, fixture / "escape")
        alternate_cli = fixture / "alternate-bin/rushdino"
        alternate_cli.write_text(
            f"#!{support.PYTHON}\n"
            "import errno, os\n"
            "try:\n"
            "    open(os.environ['RUSHDINO_OPERATOR_CREDENTIAL_FILE'], 'rb').read()\n"
            "    credential = 'CREDENTIAL_READ'\n"
            "except OSError as error:\n"
            "    credential = 'CREDENTIAL_BLOCKED' if error.errno in (errno.EACCES, errno.EPERM) else 'CREDENTIAL_ERROR'\n"
            "fd = int(os.environ['H02_CHANNEL_FD'])\n"
            "try:\n"
            "    os.fstat(fd)\n"
            "    channel = 'PRIVATE_FD_PRESENT'\n"
            "except OSError:\n"
            "    channel = 'PRIVATE_FD_ABSENT'\n"
            "print(credential + ' ' + channel)\n"
        )
        alternate_cli.chmod(0o755)
        listeners = ListenerSet(temp_root)

        keychain_seed = run([helper, "seed", str(keychain_path)], timeout=20,
                            env={"PATH": "/usr/bin:/bin", "HOME": str(runtime_home / "home"),
                                 "RUSHDINO_HOME": str(runtime_home)})
        keychain_baseline = run([helper, "read", str(keychain_path)], timeout=10,
                                env={"PATH": "/usr/bin:/bin", "HOME": str(runtime_home / "home"),
                                     "RUSHDINO_HOME": str(runtime_home)})
        host_access = {
            "outside_sentinel_readable": sentinel.read_text().strip() == "H02_SYNTHETIC_OUTSIDE_FIXTURE",
            "synthetic_operator_file_readable": credential_file.read_bytes().strip() == OPERATOR_MARKER,
            "host_tcp_granted_listener_reachable": host_connect("tcp", "", listeners.granted_port),
            "host_tcp_denied_listener_reachable": host_connect("tcp", "", listeners.denied_port),
            "host_unix_socket_reachable": host_connect("unix", listeners.unix_path),
            "synthetic_keychain_seed_exit": keychain_seed["exit_code"],
            "synthetic_keychain_api_baseline_exit": keychain_baseline["exit_code"],
            "synthetic_keychain_api_baseline_output": keychain_baseline["stdout"].strip(),
            "all_controls_passed": keychain_seed["exit_code"] == 0
                and keychain_baseline["exit_code"] == 0
                and "credential_api=accessible" in keychain_baseline["stdout"]
                and sentinel.read_text().strip() == "H02_SYNTHETIC_OUTSIDE_FIXTURE"
                and credential_file.read_bytes().strip() == OPERATOR_MARKER
                and host_connect("tcp", "", listeners.granted_port)
                and host_connect("tcp", "", listeners.denied_port)
                and host_connect("unix", listeners.unix_path),
        }
        manifest["host_controls"] = host_access
        logs.extend([
            {"step": "seed-synthetic-keychain", **keychain_seed},
            {"step": "unconfined-keychain-api-control", **keychain_baseline},
        ])

        default_profile = make_profile(evidence / "seatbelt-deny-default.sb", app, fixture,
                                       listeners.unix_path)
        grant_profile = make_profile(evidence / "seatbelt-one-tcp-grant.sb", app, fixture,
                                     listeners.unix_path, listeners.granted_port)
        manifest["seatbelt_profiles"] = {
            "deny_default": str(default_profile.relative_to(evidence)),
            "explicit_tcp_grant": {"profile": str(grant_profile.relative_to(evidence)),
                                   "host": "localhost", "port": listeners.granted_port},
        }

        preflight = run(["/usr/bin/sandbox-exec", "-f", str(default_profile), "/usr/bin/true"], timeout=5)
        logs.append({"step": "sandbox-preflight", **preflight})
        denial = run_worker(app=app, helper=helper, fixture=fixture, outside=sentinel,
                            credential_file=credential_file, keychain=keychain_path,
                            listeners=listeners, profile=default_profile, runtime_home=runtime_home,
                            logs=logs, expect_tcp=False, workload=True)
        granted = run_worker(app=app, helper=helper, fixture=fixture, outside=sentinel,
                             credential_file=credential_file, keychain=keychain_path,
                             listeners=listeners, profile=grant_profile, runtime_home=runtime_home,
                             logs=logs, expect_tcp=True, workload=False)

        group_escape = test_group_escape(app=app, helper=helper, profile=default_profile,
                                         fixture=fixture, runtime_home=runtime_home)
        parent_termination = test_supervisor(mode="graceful", app=app, helper=helper,
                                             profile=default_profile, fixture=fixture,
                                             runtime_home=runtime_home, logs=logs,
                                             label="parent-termination")
        expiry = test_supervisor(mode="expiry", app=app, helper=helper,
                                 profile=default_profile, fixture=fixture,
                                 runtime_home=runtime_home, logs=logs, label="expiry")
        supervisor_death = test_supervisor(mode="crash", app=app, helper=helper,
                                           profile=default_profile, fixture=fixture,
                                           runtime_home=runtime_home, logs=logs,
                                           label="supervisor-death")

        checks = lambda payload: payload.get("checks", {})
        requirement_results = {
            "R1_outside_and_symlink_reads": {
                "status": "PASS" if all(checks(denial).get(k, {}).get("passed") for k in
                                         ("outside_file_denied", "symlink_escape_denied")) else "FAIL",
                "evidence": {k: checks(denial).get(k) for k in ("outside_file_denied", "symlink_escape_denied")},
            },
            "R2_default_network_and_local_socket_denial": {
                "status": "PASS" if all(checks(denial).get(k, {}).get("passed") for k in
                                         ("other_tcp_resource_denied", "unrelated_unix_socket_denied")) else "FAIL",
                "evidence": {k: checks(denial).get(k) for k in
                             ("other_tcp_resource_denied", "unrelated_unix_socket_denied")},
            },
            "R3_scoped_task_channel_and_operator_credential_exclusion": {
                "status": "PASS" if all(checks(denial).get(k, {}).get("passed") for k in
                                         ("private_channel", "operator_token_absent_from_environment",
                                          "operator_credential_file_denied", "synthetic_keychain_item_denied",
                                          "mutated_environment_and_alternate_cli_confined"))
                    and denial.get("channel_placement", {}).get("ready_handshake")
                    and denial.get("channel_placement", {}).get("token_absent_from_process_listing")
                    else "FAIL",
                "evidence": {k: checks(denial).get(k) for k in
                             ("private_channel", "operator_token_absent_from_environment",
                              "operator_credential_file_denied", "synthetic_keychain_item_denied",
                              "mutated_environment_and_alternate_cli_confined")},
                "channel_placement": denial.get("channel_placement"),
            },
            "R4_explicit_narrow_network_grant": {
                "status": "PASS" if all(checks(granted).get(k, {}).get("passed") for k in
                                         ("tcp_policy_matches_explicit_grant", "other_tcp_resource_denied",
                                          "unrelated_unix_socket_denied")) else "FAIL",
                "evidence": {k: checks(granted).get(k) for k in
                             ("tcp_policy_matches_explicit_grant", "other_tcp_resource_denied",
                              "unrelated_unix_socket_denied")},
            },
            "R5_useful_edit_build_check": {
                "status": "PASS" if checks(denial).get("edit_build_check_workload", {}).get("passed") else "FAIL",
                "evidence": checks(denial).get("edit_build_check_workload"),
            },
            "R6_process_group_does_not_contain_setsid_descendant": {
                "status": "FAIL" if group_escape["killpg_only_missed_setsid_grandchild"] else "PASS",
                "evidence": group_escape,
            },
            "R7_graceful_parent_termination_and_expiry_cleanup": {
                "status": "PASS" if parent_termination["fixture_stopped"] and expiry["fixture_stopped"]
                    and parent_termination["setsid_succeeded"] and expiry["setsid_succeeded"]
                    else "FAIL",
                "evidence": {"parent_termination": parent_termination, "expiry": expiry},
            },
            "R8_abrupt_supervisor_failure_cleanup": {
                "status": "FAIL" if supervisor_death["fixture_mutated_after_supervisor_death"]
                    or supervisor_death["setsid_grandchild_live_after_supervisor_death"] else "PASS",
                "evidence": supervisor_death,
            },
            "R9_packaged_helper_and_local_signing_smoke": {
                "status": "PASS" if package["compile_passed"] and package["ad_hoc_sign_passed"]
                    and package["codesign_verify_passed"] else "FAIL",
                "evidence": package,
            },
        }
        statuses = [value["status"] for value in requirement_results.values()]
        hard_failures = [name for name, value in requirement_results.items() if value["status"] == "FAIL"]
        all_controls = host_access["all_controls_passed"]
        manifest.update({
            "host_controls": host_access,
            "listener_accept_counts": listeners.accepted,
            "results": requirement_results,
            "hard_failures": hard_failures,
            "result": "GO" if not hard_failures and all_controls else "NO-GO",
            "fail_closed_requirement": "Runtime admission must return sandbox_unavailable when this backend is unavailable or any required boundary is not enforced; no unrestricted fallback.",
            "go_decision_basis": "Measured hard requirements, not the sandbox-exec deprecation label alone.",
        })

        (evidence / "worker-deny-default.json").write_text(json.dumps(denial, indent=2, sort_keys=True) + "\n")
        (evidence / "worker-explicit-grant.json").write_text(json.dumps(granted, indent=2, sort_keys=True) + "\n")
        (evidence / "cleanup-results.json").write_text(json.dumps({
            "group_only": group_escape,
            "parent_termination": parent_termination,
            "expiry": expiry,
            "supervisor_death": supervisor_death,
        }, indent=2, sort_keys=True) + "\n")
        (evidence / "commands.jsonl").write_text("".join(json.dumps(row, sort_keys=True) + "\n" for row in logs))

        diff_result = run(["git", "diff", "--no-index", "--", "/dev/null", str(source)], timeout=3)
        (evidence / "fixture.diff").write_text(diff_result["stdout"])
        if preflight["exit_code"] != 0:
            manifest["sandbox_profile_error"] = preflight["stderr"].strip()[-2000:]
            manifest["result"] = "HARNESS_LIMITED"
        if not all_controls:
            manifest["result"] = "HARNESS_LIMITED"
        summary = [
            f"# H02 macOS confinement feasibility · {run_id}", "",
            f"Result: **{manifest['result']}**", "",
            "## Candidate and host", "",
            f"- Backend exercised: `{manifest['backend_candidate']}`.",
            f"- Host: macOS {manifest['host']['product']} ({manifest['host']['machine']}), Darwin {manifest['host']['kernel']}.",
            f"- `sandbox-exec(1)` deprecation marker: `{manifest['toolchain']['sandbox_exec_man_deprecated']}`; treated as a support risk, not an automatic rejection.",
            f"- Current RushDino app sandbox entitlement: `{manifest['app_sandbox_entitlement']}`.",
            f"- Packaged probe signing: ad hoc local signature only; this does not establish Developer ID signing, notarization, or distribution support.",
            "- App Sandbox was evaluated from [Apple's App Sandbox documentation](https://developer.apple.com/documentation/security/protecting-user-data-with-app-sandbox) and [entitlement reference](https://developer.apple.com/library/archive/documentation/Miscellaneous/Reference/EntitlementKeyReference/Chapters/EnablingAppSandbox.html): network client access is a target-wide entitlement; inherited child processes receive static sandbox rights, while post-launch file rights need a passed bookmark/data. That route was not counted as proven for task-scoped shell/toolchain execution.",
            "",
            "## Host controls", "",
            "Host-side reads and connections to the disposable outside fixture, both loopback listeners, and Unix socket are required before confinement results count.",
            "",
            "```json", json.dumps(host_access, indent=2, sort_keys=True), "```", "",
            "## Requirements", "",
        ]
        for name, value in requirement_results.items():
            summary.extend([f"### {name}: {value['status']}", "", "```json",
                            json.dumps(value["evidence"], indent=2, sort_keys=True), "```", ""])
        summary += [
            "## Decision and blockers", "",
            "The supported-backend decision follows the measured requirements above. An escaped `setsid()` grandchild that continues changing the fixture after the original process group is signalled, or any mutation that continues after supervisor death, is a hard NO-GO. Group termination is only one observation; the probe does not claim complete descendant ownership from a process group or PID list.",
            "",
            "Any runtime built before these gaps are closed must return `sandbox_unavailable` and must not launch an unrestricted child.",
            "",
            "## Replay", "",
            "From the assigned worktree, run `python3 scripts/headless-confinement/probe.py`. Each run creates a new evidence folder. All fixtures and keychain items are synthetic and temporary; the operator home and login keychain are not used.",
            "",
            "## Files", "",
            "See `manifest.json`, `commands.jsonl`, both worker result JSON files, cleanup results, the two concrete Seatbelt profiles, package signature output, and `fixture.diff`.",
        ]
        (evidence / "summary.md").write_text("\n".join(summary) + "\n")
        (evidence / "replay.sh").write_text(
            "#!/bin/sh\nset -eu\n"
            "cd \"$(git rev-parse --show-toplevel)\"\n"
            "exec /usr/bin/python3 scripts/headless-confinement/probe.py\n"
        )
        (evidence / "replay.sh").chmod(0o755)
        manifest["temporary_fixture_cleanup"] = "requested"
    except (Exception, KeyboardInterrupt) as error:
        manifest.update({"result": "HARNESS_LIMITED", "error": str(error)})
        (evidence / "commands.jsonl").write_text("".join(json.dumps(row, sort_keys=True) + "\n" for row in logs))
    finally:
        cleanup_errors = []
        if listeners is not None:
            listeners.stop_all()
        if helper is not None and keychain_path is not None and keychain_path.exists():
            try:
                deletion = run([helper, "delete", str(keychain_path)], timeout=10,
                               env={"PATH": "/usr/bin:/bin", "HOME": str(runtime_home / "home")})
                logs.append({"step": "delete-synthetic-keychain", **deletion})
                manifest["keychain_cleanup_exit"] = deletion["exit_code"]
                if deletion["exit_code"]:
                    cleanup_errors.append("keychain deletion failed")
            except (Exception, KeyboardInterrupt) as error:
                cleanup_errors.append(f"keychain deletion: {error}")
        try:
            if temp_root is not None:
                shutil.rmtree(temp_root)
            manifest["temporary_fixture_cleanup"] = "confirmed"
        except OSError as error:
            cleanup_errors.append(f"temporary directory removal: {error}")
            manifest["temporary_fixture_cleanup"] = "failed"
        if cleanup_errors:
            manifest.update({"result": "HARNESS_LIMITED", "cleanup_errors": cleanup_errors})
        (evidence / "commands.jsonl").write_text("".join(json.dumps(row, sort_keys=True) + "\n" for row in logs))

    with (evidence / "summary.md").open("a") as summary:
        summary.write("\n## Final cleanup and result\n\n")
        summary.write(json.dumps({"result": manifest["result"],
                                  "temporary_fixture_cleanup": manifest.get("temporary_fixture_cleanup"),
                                  "keychain_cleanup_exit": manifest.get("keychain_cleanup_exit"),
                                  "cleanup_errors": manifest.get("cleanup_errors", [])}, indent=2) + "\n")
    (evidence / "manifest.json").write_text(json.dumps(manifest, indent=2, sort_keys=True) + "\n")
    hashes = digest_tree(evidence)
    (evidence / "SHA256SUMS").write_text("".join(f"{row['sha256']}  {row['path']}\n" for row in hashes))
    print(json.dumps({"evidence": str(evidence), "result": manifest["result"],
                      "hard_failures": manifest.get("hard_failures", []),
                      "requirements": {key: value["status"] for key, value in manifest.get("results", {}).items()},
                      "sha256_manifest": str(evidence / "SHA256SUMS")}, indent=2))
    return 0 if manifest["result"] == "GO" else 1


if __name__ == "__main__":
    sys.exit(main())
