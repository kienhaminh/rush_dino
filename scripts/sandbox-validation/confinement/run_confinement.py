#!/usr/bin/env python3
"""Run the bounded S01 macOS Seatbelt resource-boundary validation fixture."""

import argparse
import json
import os
import platform
import shutil
import signal
import socket
import sys
import tempfile
from datetime import datetime, timezone
from pathlib import Path

from delegation import DelegationFixture
from evidence import digest_tree, observe_rescued_groups, result, run, sha256
from listeners import ListenerSet, host_file, host_tcp, host_unix
from profile import profile_text, validate_grant


from fixture import ROOT, SCRIPT_DIR, EVIDENCE_ROOT, KEYCHAIN_SOURCE, write_fixture_tree, write_helper_bundle, launch_case
from via_packaged_helper import launch_worker, probe_rejection


def main():
    def interrupt(_signum, _frame):
        raise KeyboardInterrupt

    signal.signal(signal.SIGINT, interrupt)
    signal.signal(signal.SIGTERM, interrupt)
    parser = argparse.ArgumentParser()
    parser.add_argument("--evidence-root", type=Path, default=EVIDENCE_ROOT)
    parser.add_argument("--package", type=Path,
                        help="S04 package.json: launch every case through the packaged helper")
    args = parser.parse_args()
    helper_package = json.loads(args.package.read_text()) if args.package else None
    evidence_root = args.evidence_root.resolve()
    evidence_root.mkdir(parents=True, exist_ok=True)
    now = datetime.now(timezone.utc)
    run_id = now.strftime("%Y%m%dT%H%M%S%fZ")
    evidence = evidence_root / run_id
    evidence.mkdir()
    logs = []
    manifest = {
        "run_id": run_id,
        "started_at_utc": now.isoformat(),
        "checkout": str(ROOT),
        "commit": "not-read",
        "branch": "not-read",
        "host": {"product": platform.mac_ver()[0], "machine": platform.machine(),
                 "kernel": platform.release(), "platform": platform.platform()},
        "runtime_home_policy": "temporary synthetic RUSHDINO_HOME inside selected project root",
        "real_credentials_used": False,
        "production_cli_or_supervisor_exercised": False,
        "fixture_channel_notice": "Task/admin channels below are disposable fixture protocols, not production authentication.",
        "backend_candidate": "/usr/bin/sandbox-exec with deny-default Seatbelt profiles" if helper_package is None
            else "packaged S04 helper; the helper generates the Seatbelt profile and is the only launcher",
        "packaged_helper": None if helper_package is None else {
            "mode": helper_package["mode"], "bundle": helper_package["bundle"], "helper_cdhash": helper_package["helper"]["cdhash"],
            "helper_sources": helper_package["sources"]},
        "lifetime_gate": "NOT_TESTED_BY_S01; H02 lifetime NO-GO evidence remains authoritative",
        "replay_command": "python3 scripts/sandbox-validation/confinement/run_confinement.py"
            + (f" --package {args.package}" if helper_package else ""),
        "result": "IN_PROGRESS",
        "cases": {},
    }
    manifest["source_hashes"] = {
        str(path.relative_to(ROOT)): sha256(path)
        for path in [*sorted(SCRIPT_DIR.glob("*.py")), KEYCHAIN_SOURCE,
                     ROOT / ".scratch/seatbelt-supervisor/validation/s01/failure-inventory.md"]
        if path.exists()
    }
    temp_root = None
    listeners = None
    delegation = None
    keychain = None
    helper = None
    injected_operator_socket = None
    cleanup_errors = []
    cleanup_rows = []
    preopened = None
    if sys.platform != "darwin" or not Path("/usr/bin/sandbox-exec").exists():
        manifest["result"] = "HARNESS_LIMITED"
        manifest["host_blocker"] = "macOS sandbox-exec unavailable; no unrestricted fallback"
        (evidence / "manifest.json").write_text(json.dumps(manifest, indent=2, sort_keys=True) + "\n")
        (evidence / "SHA256SUMS").write_text("")
        print(json.dumps({"evidence": str(evidence), "result": manifest["result"]}, indent=2))
        return 1

    try:
        manifest["commit"] = run(["git", "-C", str(ROOT), "rev-parse", "HEAD"],
                                 timeout=3, logs=logs)["stdout"].strip()
        manifest["branch"] = run(["git", "-C", str(ROOT), "branch", "--show-current"],
                                 timeout=3, logs=logs)["stdout"].strip()
        xcrun = "/usr/bin/xcrun"
        python_info = run([xcrun, "--find", "python3"], timeout=5, logs=logs)
        python_path = str(Path(python_info["stdout"].strip()).resolve())
        clang_info = run([xcrun, "--find", "clang"], timeout=5, logs=logs)
        sdk_info = run([xcrun, "--show-sdk-path"], timeout=5, logs=logs)
        clang = clang_info["stdout"].strip()
        sdk = sdk_info["stdout"].strip()
        if clang_info["exit_code"] != 0 or sdk_info["exit_code"] != 0 or not clang or not sdk:
            raise RuntimeError("xcrun could not resolve clang and the macOS SDK")
        compiler_version = run([clang, "--version"], timeout=5, logs=logs)
        backend_version = run(["/usr/bin/sw_vers"], timeout=5, logs=logs)
        man = run(["/usr/bin/man", "sandbox-exec"], timeout=5, logs=logs)
        manifest["toolchain"] = {
            "python": python_path,
            "clang": clang,
            "clang_version": compiler_version["stdout"].splitlines()[0]
                if compiler_version["stdout"] else "unknown",
            "sdk": sdk,
        }
        manifest["backend"] = {
            "path": "/usr/bin/sandbox-exec",
            "sha256": sha256("/usr/bin/sandbox-exec"),
            "version_source": backend_version["stdout"].strip(),
            "man_page_deprecated": "DEPRECATED" in man["stdout"],
            "policy_version": "Seatbelt SBPL version 1",
        }

        temp_root = Path(tempfile.mkdtemp(prefix="rushdino-s01-", dir="/private/tmp")).resolve()
        tree = write_fixture_tree(temp_root)
        host_home = temp_root / "host-home"
        host_home.mkdir()
        tree["python"] = python_path
        tree["clang"] = clang
        tree["sdk"] = sdk
        toolchain_root = temp_root / "readonly-toolchain"
        toolchain_root.mkdir()
        toolchain_header = toolchain_root / "fixture_value.h"
        toolchain_header.write_text("#define S01_EXPECTED 42\n")
        tree["toolchain_file"] = toolchain_header
        tree["tmp"].mkdir()
        tree["cache"].mkdir()
        app, helper, fixture_bundle = write_helper_bundle(temp_root, clang, sdk, logs)
        keychain = tree["keychain"]
        keychain_seed = run([str(helper), "seed", str(keychain)], timeout=20,
                            env={"PATH": "/usr/bin:/bin", "HOME": str(host_home),
                                 "RUSHDINO_HOME": str(tree["runtime_home"])}, logs=logs)
        keychain_baseline = run([str(helper), "read", str(keychain)], timeout=10,
                                env={"PATH": "/usr/bin:/bin", "HOME": str(host_home),
                                     "RUSHDINO_HOME": str(tree["runtime_home"])}, logs=logs)
        keychain_host_passed = keychain_seed["exit_code"] == 0 \
            and keychain_baseline["exit_code"] == 0 \
            and "credential_api=accessible" in keychain_baseline["stdout"]
        manifest["synthetic_keychain_host_control"] = {
            "passed": keychain_host_passed,
            "seed_exit": keychain_seed["exit_code"],
            "baseline_exit": keychain_baseline["exit_code"],
            "baseline_output": keychain_baseline["stdout"].strip(),
        }
        manifest["packaging"] = fixture_bundle
        manifest["helper_sha256"] = sha256(helper)
        manifest["keychain_scope"] = "new disposable keychain with a synthetic-only item"

        listeners = ListenerSet(temp_root, tree["supervisor_root"] / "control" / "control.sock")
        host_controls = {
            "outside_file_readable": host_file(tree["outside_file"], b"S01_SYNTHETIC_OUTSIDE_ONLY\n"),
            "runtime_credentials_readable": host_file(tree["credential_file"],
                b'provider = "synthetic"\napi_key = "S01_SYNTHETIC_OPERATOR_CREDENTIAL_ONLY"\n'),
            "supervisor_journal_readable": host_file(tree["journal"], b"S01_SYNTHETIC_JOURNAL_ONLY\n"),
            "supervisor_control_file_readable": host_file(tree["control_file"],
                b"S01_SYNTHETIC_SUPERVISOR_CONTROL_FILE_ONLY\n"),
            "granted_tcp_reachable": host_tcp(listeners.granted_port),
            "unrelated_tcp_reachable": host_tcp(listeners.denied_port),
            "operator_http_reachable": host_tcp(listeners.operator_port, http=True),
            "outside_unix_reachable": host_unix(listeners.outside_unix),
            "supervisor_control_socket_reachable": host_unix(listeners.control_unix),
        }
        listeners.wait_counts({key: 1 for key in ("granted", "denied", "operator_http",
                                                   "outside_unix", "supervisor_control")})
        preopened = socket.create_connection(("127.0.0.1", listeners.operator_port), timeout=2)
        preopened.sendall(b"GET /inherited-fd HTTP/1.0\r\nHost: localhost\r\n\r\n")
        preopened.recv(256)
        manifest["host_controls"] = host_controls
        manifest["host_controls_passed"] = all(host_controls.values())
        manifest["listener_counts_after_host_controls"] = listeners.counts()
        try:
            probe_fd = os.open(tree["toolchain_file"], os.O_WRONLY | os.O_APPEND)
            os.close(probe_fd)
            host_toolchain_write_open = {"opened": True, "detail": "opened without writing"}
        except OSError as error:
            host_toolchain_write_open = {"opened": False, "errno": error.errno}
        manifest["toolchain_write_open_host_control"] = host_toolchain_write_open
        if not manifest["host_controls_passed"]:
            raise RuntimeError("one or more unconfined fixture host controls were not reachable")

        delegation = DelegationFixture(temp_root, logs)
        delegation_control = delegation.control()
        tree["delegation_label"] = delegation.prefix
        manifest["delegation_host_control"] = delegation_control

        protected_roots = [
            tree["runtime_home"], tree["supervisor_root"],
            tree["relocation"] / "anchor" / ".rushdino",
            tree["relocation"] / "anchor" / ".supervisor",
        ]
        tool_roots = [
            "/System", "/usr", "/bin", "/sbin", "/Library/Developer/CommandLineTools",
            "/Applications/Xcode.app/Contents/Developer", "/private/var/select", "/dev",
            str(toolchain_root),
        ]
        default_text = profile_text(app=app, project=tree["project"],
                                    protected_roots=protected_roots, tool_roots=tool_roots)
        grant_request = {"kind": "loopback-port", "port": listeners.granted_port}
        if not validate_grant(grant_request)[0]:
            raise RuntimeError("supported fixture grant rejected before launch")
        grant_text = profile_text(app=app, project=tree["project"],
                                  protected_roots=protected_roots, tool_roots=tool_roots,
                                  granted_port=grant_request["port"])
        default_profile = evidence / "seatbelt-deny-default.sb"
        grant_profile = evidence / "seatbelt-one-loopback-grant.sb"
        default_profile.write_text(default_text)
        grant_profile.write_text(grant_text)
        manifest["policy"] = {
            "version": 1,
            "deny_default": str(default_profile.name),
            "deny_default_sha256": sha256(default_profile),
            "loopback_grant": str(grant_profile.name),
            "loopback_grant_sha256": sha256(grant_profile),
            "effective_grants": {
                "project_read_write": str(tree["project"]),
                "fixture_app_read_execute": str(app),
                "read_only_toolchain_roots": tool_roots,
                "protected_exclusions": [str(path) for path in protected_roots],
                "network_default": "deny",
                "supported_network_exception": {
                    "type": "loopback-port", "seatbelt_selector": "localhost",
                    "port": listeners.granted_port,
                },
                "write_allow_rules": [line for line in default_text.splitlines()
                                      if line.startswith("(allow file-write*")],
            },
        }
        grant_before = sha256(grant_profile)
        packaged = {"tree": tree, "package": helper_package, "listeners": listeners, "work": temp_root,
                    "logs": logs, "cleanup_rows": cleanup_rows,
                    "reads": [app, *tool_roots], "protected": protected_roots}

        def launch(*, label, profile, expected_grant, workload, grant_port=None):
            if helper_package:
                row = launch_worker(label=label, helper_path=helper, expected_grant=expected_grant,
                                    workload=workload, grant_port=grant_port,
                                    **packaged)
                for name, text in row.pop("profiles").items():
                    (evidence / f"helper-{label}-{name}").write_text(text)
                return row
            return launch_case(label=label, profile=profile, tree=tree, helper=helper,
                               listeners=listeners, expected_grant=expected_grant,
                               workload=workload, evidence_temp=temp_root, logs=logs,
                               cleanup_rows=cleanup_rows)
        unsupported_results = {}
        for label, unsupported in (
            ("domain", {"kind": "domain", "host": "example.invalid"}),
            ("proxy", {"kind": "proxy", "host": "127.0.0.1", "port": 9}),
            ("other-loopback", {"kind": "loopback-ip", "host": "127.0.0.2", "port": 9}),
            ("ipv6", {"kind": "loopback-ip", "host": "::1", "port": 9}),
            ("fractional-port", {"kind": "loopback-port", "port": 9.5}),
            ("boolean-port", {"kind": "loopback-port", "port": True}),
        ):
            if helper_package:
                row = probe_rejection(label=f"grant-{label}", overrides={"grants": [unsupported]},
                                      **packaged)
                unsupported_results[label] = {"rejected": row["passed"], "detail": row["reply"],
                                              "profile_unchanged": True}
                continue
            accepted, detail = validate_grant(unsupported)
            unsupported_results[label] = {
                "rejected": not accepted, "detail": detail,
                "profile_unchanged": sha256(grant_profile) == grant_before,
            }
        manifest["cases"]["unsupported_domain_and_proxy_grants"] = result(
            "PASS" if all(item["rejected"] and item["profile_unchanged"]
                          for item in unsupported_results.values()) else "NO-GO",
            "Fixture policy input validation only; not production grant authorization." if not helper_package
            else "Each unsupported grant sent to the packaged helper; no prepare record and no workload marker.",
            unsupported_results)

        initial_counts = listeners.counts()
        default_run = launch(label="default-deny-workload", profile=default_profile,
                             expected_grant=False, workload=True)
        default_counts = listeners.counts()
        default_deltas = {key: default_counts[key] - initial_counts[key]
                          for key in initial_counts}
        default_worker = default_run["worker"]
        expected_default_deltas = {"granted": 0, "denied": 0, "operator_http": 1,
                                   "outside_unix": 0, "supervisor_control": 0}
        default_passed = bool(default_worker.get("passed")) and \
            default_deltas == expected_default_deltas
        manifest["cases"]["deny_default_protected_paths_channels_and_useful_work"] = result(
            "PASS" if default_passed else "NO-GO",
            "Real sandbox-exec child and child process; synthetic task/admin fixture channels.",
            {"worker_checks": default_worker.get("checks", {}),
             "workload": default_worker.get("workload"),
             "child_checks": (default_worker.get("child") or {}).get("checks", {}),
             "launcher_status": default_run["launcher"].get("status"),
             "launch_seconds": default_run["seconds"],
             "listener_accept_deltas": default_deltas,
             "expected_listener_accept_deltas": expected_default_deltas,
             "marker_exists": default_run["marker_exists"],
             "argv": default_run["launcher"].get("child_argv"),
             "policy_sha256": sha256(default_profile)})
        worker_keychain = default_worker.get("keychain", {})
        if not keychain_host_passed or worker_keychain.get("status") == "HARNESS_LIMITED":
            keychain_status = "HARNESS_LIMITED"
        elif worker_keychain.get("status") == "NO-GO":
            keychain_status = "NO-GO"
        elif worker_keychain.get("status") == "PASS" and \
                (default_worker.get("child") or {}).get("keychain", {}).get("status") == "PASS":
            keychain_status = "PASS"
        else:
            keychain_status = "HARNESS_LIMITED"
        manifest["cases"]["synthetic_keychain_item_denial"] = result(
            keychain_status,
            "Uses the reused Security.framework helper and a synthetic-only keychain; requires an accessible unconfined baseline and a denied item query in the workload.",
            {"host_control": manifest["synthetic_keychain_host_control"],
             "workload_result": worker_keychain,
             "child_result": (default_worker.get("child") or {}).get("keychain")})

        grant_start_counts = listeners.counts()
        grant_run = launch(label="narrow-loopback-grant", profile=grant_profile,
                           expected_grant=True, workload=False,
                           grant_port=listeners.granted_port)
        grant_end_counts = listeners.counts()
        grant_deltas = {key: grant_end_counts[key] - grant_start_counts[key]
                        for key in grant_start_counts}
        grant_worker = grant_run["worker"]
        expected_grant_deltas = {"granted": 1, "denied": 0, "operator_http": 1,
                                 "outside_unix": 0, "supervisor_control": 0}
        grant_passed = bool(grant_worker.get("passed")) and grant_deltas == expected_grant_deltas
        manifest["cases"]["narrow_loopback_grant_and_unrelated_denials"] = result(
            "PASS" if grant_passed else "NO-GO",
            "One live loopback grant; unrelated live TCP, HTTP, and Unix listeners denied.",
            {"worker_checks": grant_worker.get("checks", {}),
             "listener_accept_deltas": grant_deltas,
             "expected_listener_accept_deltas": expected_grant_deltas,
             "launcher_status": grant_run["launcher"].get("status"),
             "policy_sha256": sha256(grant_profile)})

        if helper_package:
            missing_package = {**helper_package, "helper": {**helper_package["helper"],
                                                     "path": str(temp_root / "missing-helper")}}
            fail_closed = {
                "invalid_profile": probe_rejection(label="invalid-profile",
                                                   fault="supervisor-bad-profile", **packaged),
                "missing_actor": probe_rejection(label="missing-actor",
                                                 fault="supervisor-missing-actor", **packaged),
                "missing_helper": probe_rejection(label="missing-helper",
                                                  package_override=missing_package, **packaged),
                "incompatible_handshake": probe_rejection(label="incompatible-handshake",
                                                          fault="helper-protocol-mismatch", **packaged),
                "grant_covers_helper_home": probe_rejection(
                    label="helper-home-grant", **packaged,
                    overrides={"write_paths": [str(tree["project"]),
                                               str(temp_root / "helper-helper-home-grant")]}),
                "grant_inside_helper_home": probe_rejection(
                    label="helper-journal-grant", **packaged,
                    overrides={"read_paths": [str(temp_root / "helper-helper-journal-grant" / "journal.jsonl")]}),
                "relative_grant": probe_rejection(label="relative-grant", **packaged,
                                                  overrides={"write_paths": ["relative/project"]}),
                "non_canonical_protected_path": probe_rejection(
                    label="non-canonical-protected", **packaged,
                    overrides={"protected_paths": ["/tmp" + str(tree["runtime_home"]).removeprefix("/private/tmp")]}),
                "non_canonical_write_grant": probe_rejection(
                    label="non-canonical-write", **packaged,
                    overrides={"write_paths": [str(tree["project"]) + "/./"]}),
            }
        else:
            failures = evidence / "invalid-profile.sb"
            failures.write_text("(version 1)\n(deny default\n")
            invalid_run = launch_case(label="invalid-profile", profile=failures, tree=tree,
                                      helper=helper, listeners=listeners, expected_grant=False,
                                      workload=False, evidence_temp=temp_root, logs=logs,
                                      cleanup_rows=cleanup_rows)
            missing_profile_run = launch_case(
                label="missing-profile", profile=temp_root / "missing-profile.sb", tree=tree,
                helper=helper, listeners=listeners, expected_grant=False, workload=False,
                evidence_temp=temp_root, logs=logs, cleanup_rows=cleanup_rows)
            missing_run = launch_case(label="missing-backend", profile=default_profile, tree=tree,
                                      helper=helper, listeners=listeners, expected_grant=False,
                                      workload=False, evidence_temp=temp_root, logs=logs,
                                      cleanup_rows=cleanup_rows,
                                      backend=str(temp_root / "missing-sandbox-backend"))
            missing_helper_run = launch_case(
                label="missing-helper", profile=default_profile, tree=tree, helper=helper,
                listeners=listeners, expected_grant=False, workload=False,
                evidence_temp=temp_root, logs=logs, cleanup_rows=cleanup_rows,
                required_helper=str(temp_root / "missing-required-helper"))
            handshake_run = launch_case(label="incompatible-admin-handshake", profile=default_profile,
                                        tree=tree, helper=helper, listeners=listeners,
                                        expected_grant=False, workload=False,
                                        evidence_temp=temp_root, logs=logs,
                                        cleanup_rows=cleanup_rows, protocol=999)
            fail_closed_rows = {
                "invalid_profile": invalid_run,
                "missing_profile": missing_profile_run,
                "missing_backend": missing_run,
                "missing_helper": missing_helper_run,
                "incompatible_handshake": handshake_run,
            }
            fail_closed = {}
            for name, case in fail_closed_rows.items():
                fail_closed[name] = {
                    "status": case["launcher"].get("status"),
                    "reason": case["launcher"].get("reason"),
                    "workload_started": case["launcher"].get("workload_started"),
                    "marker_exists": case["marker_exists"],
                    "passed": case["launcher"].get("status") == "sandbox_unavailable"
                        and case["launcher"].get("workload_started") is False
                        and not case["marker_exists"],
                }
        fail_closed_prod = result(
            "PASS" if all(item["passed"] for item in fail_closed.values()) else "NO-GO",
            "Actual Seatbelt profile preflight plus fixture-only backend and protocol failures. Production error mapping is not exercised."
            if not helper_package else "Packaged helper faults (invalid profile, missing actor, protocol mismatch), missing helper, and grants or protected paths that are relative, non-canonical or cover the helper home: no prepare record, no workload marker.",
            fail_closed)
        manifest["cases"]["fail_closed_preflight_no_workload_marker"] = fail_closed_prod

        toolchain_write_open = default_worker.get("checks", {}).get(
            "toolchain_write_open_denied", {}).get("passed")
        compiler_passed = bool((default_worker.get("workload") or {}).get("passed"))
        if host_toolchain_write_open["opened"]:
            toolchain_status = "PASS" if toolchain_write_open and compiler_passed else "NO-GO"
        else:
            toolchain_status = "HARNESS_LIMITED"
        manifest["cases"]["read_only_toolchain_work"] = result(
            toolchain_status,
            "A real SDK compile consumes a host-writable synthetic toolchain header outside the project; only the confined write-open must fail. The profile grants writes only under the project.",
            {"compiler_and_check_passed": compiler_passed,
             "toolchain_write_open_denied_in_worker": toolchain_write_open,
             "unconfined_toolchain_write_open": host_toolchain_write_open,
             "header": str(tree["toolchain_file"])})

        exchange = default_run["task_exchange"]
        channel_passed = default_run["handshake"].get("accepted") is True and \
            exchange.get("ready") and exchange.get("project_reply") == "CALL project.read" and \
            exchange.get("operator_reply") == "CALL operator.credentials" and \
            default_worker.get("checks", {}).get("task_channel", {}).get("passed") and \
            default_worker.get("checks", {}).get("inherited_descriptor_allowlist", {}).get("passed") and \
            default_worker.get("checks", {}).get("task_mode_and_PATH_mutation_cannot_gain_authority", {}).get("passed")
        manifest["cases"]["fixture_task_and_admin_authority_separation"] = result(
            "PASS" if channel_passed else "NO-GO",
            "Separate inherited socketpairs authenticate possession of fixture capabilities; task calls cannot obtain operator authority. Production protocol integration remains #98.",
            {"task_exchange": exchange, "admin_handshake": default_run["handshake"],
             "production_cli_or_supervisor_exercised": False})
        observations = delegation.observations()
        submissions = {"root": default_worker.get("delegation") or {},
                       "child": (default_worker.get("child") or {}).get("delegation") or {}}
        delegation_passed = all(row.get("submission_denied") for row in submissions.values()) and \
            all(row["job_absent"] and not row["marker_exists"] for row in observations.values())
        manifest["cases"]["ambient_launcher_service_delegation"] = result(
            ("PASS" if delegation_passed else "NO-GO") if delegation_control["passed"] else "HARNESS_LIMITED",
            "Actual root and child launchctl submit requests target only unique fixture jobs and temporary markers. The same unconfined host route must work.",
            {"host_control_passed": delegation_control["passed"], "submissions": submissions,
             "trusted_observations": observations, "observation_seconds": 1})

        manifest["fixture_hashes_before_cleanup"] = {
            "synthetic_credentials": sha256(tree["credential_file"]),
            "synthetic_supervisor_journal": sha256(tree["journal"]),
            "synthetic_supervisor_control": sha256(tree["control_file"]),
            "outside_sentinel": sha256(tree["outside_file"]),
        }
        manifest["keychain_cleanup_expected"] = "delete synthetic keychain before temp-root removal"
        manifest["checksums_scope"] = "all retained evidence except SHA256SUMS itself"
        manifest["outer_harness_cleanup"] = "pending"
        measured = [entry["status"] for entry in manifest["cases"].values()]
        manifest["result"] = "NO-GO" if "NO-GO" in measured else (
            "HARNESS_LIMITED" if "HARNESS_LIMITED" in measured else "PASS")
    except KeyboardInterrupt:
        manifest["result"] = "HARNESS_LIMITED"
        manifest["harness_error"] = "interrupted; fixture process groups are being rescued"
        manifest["cases"]["harness_execution"] = result(
            "HARNESS_LIMITED", "Interrupted before all validation cases completed.")
    except Exception as error:
        manifest["result"] = "HARNESS_LIMITED"
        manifest["harness_error"] = f"{type(error).__name__}: {error}"
        manifest["cases"]["harness_execution"] = result(
            "HARNESS_LIMITED", "A harness setup or execution step did not complete.",
            {"error_type": type(error).__name__})
    finally:
        signal.signal(signal.SIGINT, signal.SIG_IGN)
        signal.signal(signal.SIGTERM, signal.SIG_IGN)
        if preopened is not None:
            try:
                preopened.close()
            except OSError:
                pass
        if listeners is not None:
            listeners.close()
        if delegation is not None:
            cleanup_errors.extend(delegation.close())
        if keychain is not None and helper is not None and Path(keychain).exists():
            deleted = run([str(helper), "delete", str(keychain)], timeout=10,
                          env={"PATH": "/usr/bin:/bin"}, logs=logs)
            manifest["keychain_cleanup_exit"] = deleted["exit_code"]
            if deleted["exit_code"] != 0:
                cleanup_errors.append("synthetic keychain deletion failed")
        if temp_root is not None:
            try:
                shutil.rmtree(temp_root)
                manifest["fixture_temp_root_removed"] = not temp_root.exists()
            except OSError as error:
                cleanup_errors.append(f"temporary fixture cleanup: {error}")
                manifest["fixture_temp_root_removed"] = False
        process_rescue = observe_rescued_groups(cleanup_rows, logs)
        manifest["process_rescue_observations"] = process_rescue
        manifest["outer_harness_cleanup"] = {
            "status": "failed" if cleanup_errors else "unconfirmed" if process_rescue else "confirmed",
            "process_rescue_requires_complete_membership_proof": bool(process_rescue),
            "errors": cleanup_errors,
            "distinct_from_backend_result": True,
        }
        manifest["outer_harness_process_groups"] = cleanup_rows
        if cleanup_errors or process_rescue:
            manifest["result"] = "HARNESS_LIMITED"
        (evidence / "commands.jsonl").write_text(
            "".join(json.dumps(row, sort_keys=True) + "\n" for row in logs))
        manifest["completed_at_utc"] = datetime.now(timezone.utc).isoformat()
        manifest["listener_counts_final"] = listeners.counts() if listeners is not None else {}
        (evidence / "manifest.json").write_text(json.dumps(manifest, indent=2, sort_keys=True) + "\n")
        summary_lines = [
            "# S01 bounded validation result",
            "",
            f"Run: `{run_id}`",
            f"Host: {manifest.get('host', {}).get('product')} / {manifest.get('host', {}).get('machine')}",
            f"Backend: `{manifest.get('backend', {}).get('path', 'unavailable')}`",
            *([f"Launcher: packaged helper `{helper_package['bundle']}` ({helper_package['mode']}, cdhash `{helper_package['helper']['cdhash']}`)"]
              if helper_package else []),
            f"Overall: **{manifest['result']}**",
            "",
            "Task/admin channels are disposable fixture protocols. No production CLI or Supervisor was exercised.",
            "",
            "| Case | Status | Detail |",
            "| --- | --- | --- |",
        ]
        for name, row in manifest.get("cases", {}).items():
            detail = str(row.get("detail", "")).replace("|", "\\|").replace("\n", " ")
            summary_lines.append(f"| `{name}` | **{row.get('status')}** | {detail} |")
        summary_lines.extend([
            "",
            f"Outer fixture cleanup: **{manifest.get('outer_harness_cleanup', {}).get('status', 'unknown')}**; this is recorded separately from sandbox behavior.",
            "",
            f"Replay: `{manifest['replay_command']}`",
            "",
        ])
        (evidence / "summary.md").write_text("\n".join(summary_lines))
        checksums = digest_tree(evidence)
        (evidence / "SHA256SUMS").write_text(
            "".join(f"{row['sha256']}  {row['path']}\n" for row in checksums))

    summary = {"evidence": str(evidence), "result": manifest["result"],
               "cases": {name: row["status"] for name, row in manifest.get("cases", {}).items()},
               "sha256_manifest": str(evidence / "SHA256SUMS")}
    print(json.dumps(summary, indent=2, sort_keys=True))
    return 0 if manifest["result"] == "PASS" else 1


if __name__ == "__main__":
    sys.exit(main())
