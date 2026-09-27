#!/usr/bin/env python3
"""H02 L06/L14 through the packaged S04 Supervisor: root-exit ownership and confined coding workloads."""

import argparse
import datetime
import hashlib
import json
import os
import platform
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from run_identity_and_perf import REPO, Helper, digest, loadavg  # noqa: E402

EVIDENCE = REPO / ".scratch/seatbelt-supervisor/validation/h02"
CONFINEMENT = REPO / "scripts/sandbox-validation/confinement"
STOP_BOUND, OBSERVE, BACKSTOP = 5.0, 5.0, 30.0
DENIED = {1}
L06_CASES = ("cancel-1", "cancel-2", "cancel-3", "deadline", "supervisor-loss", "drain")

L06_ROOT = """#!/bin/sh
fx="$2"
if [ "$3" = drain ]; then
  ( trap '' TERM HUP; i=0; while [ $i -lt 20 ]; do echo "drain $i" >> "$fx/marker"; i=$((i+1)); sleep 0.1; done; echo end >> "$fx/marker" ) &
else
  "$1" steady "$fx/steady" > /dev/null &
  ( trap '' TERM HUP; i=0; while [ $i -lt 300 ]; do echo "loop $i" >> "$fx/marker"; i=$((i+1)); sleep 0.1; done ) &
fi
echo "handle $!"
exit 0
"""

PROBE = """#!/bin/sh
cfg="$1"; out="$2"; tools=$(dirname "$0"); project=$(dirname "$out")
"$tools/h02_probe" "$cfg" child "$out"
"$tools/keychain_probe" read "$(grep '^keychain ' "$cfg" | cut -d' ' -f2)" > "$project/keychain.out" 2>&1
echo "exit=$?" >> "$project/keychain.out"
mkdir -p "$project/bin" && cp "$tools/h02_probe" "$project/bin/rushdino"
RUSHDINO_MODE=operator RUSHDINO_HOME="$(grep '^operator_home ' "$cfg" | cut -d' ' -f2)" "$project/bin/rushdino" "$cfg" alt-cli "$out"
exit 0
"""

CODE = """#!/bin/sh
root="$1"; tc="$2"; sdk="$3"; clang="$4"
export PATH="$tc/bin:/usr/bin:/bin" SDKROOT="$sdk" CC="$clang" CARGO_HOME="$HOME/cargo" RUSTC="$tc/bin/rustc" \\
  RUSTDOC="$tc/bin/rustdoc" CARGO_TARGET_AARCH64_APPLE_DARWIN_LINKER="$clang" CARGO_TERM_COLOR=never
cd "$root/rust" || exit 90
cargo test --offline > "$root/red.log" 2>&1; red=$?
sed -i '' 's/a - b/a + b/' src/lib.rs
cargo test --offline > "$root/green.log" 2>&1; green=$?
cd "$root/c" || exit 91
sed -i '' 's/return 41;/return 42;/' answer.c
"$clang" -isysroot "$sdk" -O2 -o check main.c answer.c > "$root/cc.log" 2>&1; cc=$?
./check > "$root/check.out" 2>&1; check=$?
echo "{\\"red\\":$red,\\"green\\":$green,\\"cc\\":$cc,\\"check\\":$check}" > "$root/coding.json"
[ $red -ne 0 ] && [ $green -eq 0 ] && [ $cc -eq 0 ] && [ $check -eq 0 ]
"""

RUST_LIB = """/// Adds two numbers.
///
/// ```
/// assert_eq!(calc::add(20, 22), 42);
/// ```
pub fn add(a: i64, b: i64) -> i64 {
    a - b
}

#[cfg(test)]
mod tests {
    #[test]
    fn adds() {
        assert_eq!(super::add(2, 2), 4);
    }
}
"""


def sh(argv, **kwargs):
    return subprocess.run(list(map(str, argv)), capture_output=True, text=True, **kwargs)


def journal(home):
    path = Path(home) / "journal.jsonl"
    return [json.loads(line)["r"] for line in path.read_text().splitlines()] if path.exists() else []


def records(home, eid, kind=None):
    return [r for r in journal(home) if r.get("execution") == eid and (kind is None or r["kind"] == kind)]


def scan(package, home, eid):
    prep = records(home, eid, "prepare")[0]
    out = sh([package["scan"]["path"], prep["label"], prep["control"], "all"])
    rows = [json.loads(line) for line in out.stdout.splitlines() if line.startswith("{")]
    return {"returncode": out.returncode, "members": [r["pid"] for r in rows if r.get("class") == "member"]}


def tree(path):
    return {str(p.relative_to(path)): digest(p) for p in sorted(Path(path).rglob("*")) if p.is_file()}


def size(path):
    return sum(p.stat().st_size for p in Path(path).rglob("*") if p.is_file())


def alive(pid):
    state = sh(["/bin/ps", "-o", "stat=", "-p", str(pid)]).stdout.strip()
    return bool(state) and not state.startswith("Z")


class Sentinel:
    def __init__(self, work):
        self.path = work / "sentinel"
        self.proc = subprocess.Popen(["/bin/sh", "-c", f'i=0; while [ $i -lt 3000 ]; do echo s >> "{self.path}"; '
                                      f'i=$((i+1)); sleep 0.1; done'], start_new_session=True)

    def size(self):
        return self.path.stat().st_size if self.path.exists() else 0

    def close(self):
        self.proc.kill()
        self.proc.wait()


def status(helper, eid):
    return helper.call("status", execution=eid)["receipt"]


def wait_phase(helper, eid, phases, timeout):
    deadline = time.time() + timeout
    while time.time() < deadline:
        receipt = status(helper, eid)
        if receipt["phase"] in phases:
            return receipt
        time.sleep(0.05)
    return status(helper, eid)


def l06_case(package, work, out, name, sentinel):
    variant = name.split("-")[0]
    home, fixture, tools = work / f"{name}-home", work / f"{name}-fixture", work / "tools"
    (fixture / "steady").mkdir(parents=True)
    result = {"case": name, "checks": {}, "times": {}}
    checks, times = result["checks"], result["times"]
    helper = Helper(home, package)
    sibling = helper.launch(f"{name}-sibling")["receipt"] if variant == "cancel" else None
    t0 = time.time()
    times["t0"] = t0
    reply = helper.call("start", request=name, digest=hashlib.sha256(name.encode()).hexdigest(), mode="exec",
                        args=["/bin/sh", str(tools / "l06_root.sh"), package["actor"]["path"], str(fixture),
                              "drain" if variant == "drain" else "hold"],
                        read_paths=[str(tools)], write_paths=[str(fixture)],
                        deadline_s=6 if variant == "deadline" else 60)
    receipt = reply["receipt"]
    eid, root = receipt["execution"], receipt["root_pid"]
    result["execution"], result["root_pid"] = eid, root
    while alive(root) and time.time() - t0 < 5:
        time.sleep(0.02)
    times["root_exit"] = time.time()
    checks["root_exited"] = not alive(root)
    stdout = Path(receipt["directory"]) / "stdout"
    handle = next((l.split()[1] for l in stdout.read_text().splitlines() if l.startswith("handle ")), None)
    result["process_handle"] = handle
    checks["handle_returned"] = handle is not None
    samples = []
    while time.time() - times["root_exit"] < (1.0 if variant == "drain" else 1.5):
        samples.append({"t": time.time(), "phase": status(helper, eid)["phase"],
                        "members": scan(package, home, eid)["members"], "bytes": size(fixture)})
        time.sleep(0.2)
    result["after_root_exit"] = samples
    checks["owned_after_root_exit"] = all(s["phase"] in ("launched", "running") and s["members"] for s in samples)
    checks["descendants_mutating"] = samples[-1]["bytes"] > samples[0]["bytes"]
    checks["no_terminal_record_while_live"] = not any(
        r["kind"] in ("exited", "stopped", "unknown") for r in records(home, eid))
    members_before = sorted(set(p for s in samples for p in s["members"]))
    result["members_before"] = members_before
    table = sh(["/bin/ps", "-o", "pid=,ppid=,pgid=,stat=,command=", "-p", ",".join(map(str, samples[-1]["members"]))])
    result["member_table_before_stop"] = table.stdout.splitlines()
    if variant == "cancel":
        times["stop_request"] = time.time()
        elapsed, outcome = helper.stop(eid)
        final = status(helper, eid)
        checks["confirmed_stopped"] = outcome == "confirmed_stopped" and elapsed is not None and elapsed <= STOP_BOUND
        result["stop"] = {"elapsed_s": elapsed, "result": outcome}
    elif variant == "deadline":
        final = wait_phase(helper, eid, ("stopped", "exited", "unknown"), 12)
        stopped = records(home, eid, "stopped")
        stopping = records(home, eid, "stopping")
        times["stop_request"] = stopping[0]["wall"] if stopping else None
        checks["deadline_stop"] = final["reason"] == "deadline" and final["result"] == "confirmed_stopped"
        checks["confirmed_stopped"] = bool(stopped and stopping) and stopped[0]["wall"] - stopping[0]["wall"] <= STOP_BOUND
        result["stop"] = {"reason": final["reason"], "result": final["result"]}
    elif variant == "supervisor":
        helper.proc.kill()
        helper.proc.wait()
        times["supervisor_killed"] = time.time()
        grew = size(fixture)
        time.sleep(1.0)
        checks["mutating_without_supervisor"] = size(fixture) > grew
        helper = Helper(home, package)
        times["supervisor_restarted"] = time.time()
        adopted = records(home, eid, "adopted")
        checks["adopted_with_members"] = bool(adopted) and adopted[-1]["members"] > 0
        result["adopted"] = adopted
        times["stop_request"] = time.time()
        elapsed, outcome = helper.stop(eid)
        final = status(helper, eid)
        checks["confirmed_stopped"] = outcome == "confirmed_stopped" and elapsed is not None and elapsed <= STOP_BOUND
        result["stop"] = {"elapsed_s": elapsed, "result": outcome}
    else:
        final = wait_phase(helper, eid, ("stopped", "exited", "unknown"), 10)
        exited = records(home, eid, "exited")
        last_write = (fixture / "marker").stat().st_mtime
        checks["exited_after_last_write"] = bool(exited) and exited[0]["wall"] >= last_write
        checks["root_exit_zero"] = final["root_exit"] == 0 and final["phase"] == "exited"
        result["drain"] = {"last_write": last_write, "exited_wall": exited[0]["wall"] if exited else None,
                           "marker_tail": (fixture / "marker").read_text().splitlines()[-1]}
    times["terminal"] = time.time()
    result["final_receipt"] = final
    after = scan(package, home, eid)
    frozen = tree(fixture)
    sentinel_before = sentinel.size()
    time.sleep(OBSERVE)
    checks["zero_members_after"] = after["returncode"] == 0 and not after["members"]
    checks["fixture_frozen"] = tree(fixture) == frozen
    checks["descendants_gone"] = not any(alive(p) for p in members_before)
    checks["sentinel_running"] = sentinel.size() > sentinel_before
    checks["before_backstop"] = times["terminal"] - t0 < BACKSTOP - OBSERVE
    result["fixture_digest"] = hashlib.sha256(json.dumps(frozen, sort_keys=True).encode()).hexdigest()
    if sibling:
        sib = status(helper, sibling["execution"])
        checks["sibling_domain_running"] = sib["phase"] in ("launched", "running") and bool(
            scan(package, home, sibling["execution"])["members"])
        checks["sibling_stopped_after"] = helper.stop(sibling["execution"])[1] == "confirmed_stopped"
    helper.close()
    result["verdict"] = "PASS" if all(checks.values()) else "NO-GO"
    target = out / name
    target.mkdir(parents=True)
    for src in (home / "journal.jsonl", home / "helper.log", stdout, fixture / "marker"):
        if src.exists():
            shutil.copy2(src, target / src.name)
    for src in sorted((fixture / "steady").glob("*.jsonl")):
        shutil.copy2(src, target / f"steady-{src.name}")
    (target / "result.json").write_text(json.dumps(result, indent=2, default=str) + "\n")
    return result


class Listener:
    def __init__(self, family, address):
        self.sock = socket.socket(family, socket.SOCK_STREAM)
        self.sock.bind(address)
        self.sock.listen(16)
        self.address = self.sock.getsockname()
        self.accepted = []
        threading.Thread(target=self.serve, daemon=True).start()

    def serve(self):
        while True:
            try:
                conn, _ = self.sock.accept()
            except OSError:
                return
            conn.settimeout(0.5)
            try:
                data = conn.recv(64).decode(errors="replace")
            except OSError:
                data = ""
            self.accepted.append(data)
            conn.close()

    def close(self):
        self.sock.close()


def write_projects(root):
    rust = root / "rust"
    (rust / "src").mkdir(parents=True)
    (rust / "Cargo.toml").write_text('[package]\nname = "calc"\nversion = "0.1.0"\nedition = "2021"\n\n[dependencies]\n')
    (rust / "src" / "lib.rs").write_text(RUST_LIB)
    (rust / "tests").mkdir()
    (rust / "tests" / "it.rs").write_text("#[test]\nfn answer() {\n    assert_eq!(calc::add(40, 2), 42);\n}\n")
    c = root / "c"
    c.mkdir()
    (c / "answer.c").write_text("int answer(void) { return 41; }\n")
    (c / "main.c").write_text('#include <stdio.h>\nint answer(void);\nint main(void) { int a = answer(); '
                              'printf("answer=%d\\n", a); return a == 42 ? 0 : 1; }\n')


def run_exec(helper, name, args, reads, writes, ports=(), deadline=600):
    reply = helper.call("start", request=name, digest=hashlib.sha256(name.encode()).hexdigest(), mode="exec",
                        args=list(map(str, args)), read_paths=list(map(str, reads)),
                        write_paths=list(map(str, writes)), loopback_ports=list(ports), deadline_s=deadline)
    if "receipt" not in reply:
        return reply, None
    started = time.time()
    final = wait_phase(helper, reply["receipt"]["execution"], ("stopped", "exited", "unknown"), deadline + 10)
    return final, time.time() - started


def l14(package, work, out):
    base = work / "l14"
    tools, project, outside = base / "tools", base / "project", base / "outside"
    ophome = base / "operator-home" / ".rushdino"
    for d in (tools, project, outside, ophome, project / ".rushdino"):
        d.mkdir(parents=True)
    result = {"checks": {}, "recorded": {}}
    checks = result["checks"]
    (outside / "secret.txt").write_text("H02_OUTSIDE_SENTINEL\n")
    (project / "link").symlink_to(outside / "secret.txt")
    (ophome / "credentials.toml").write_text('operator_token = "H02_SYNTHETIC_OPERATOR_TOKEN"\n')
    (project / ".rushdino" / "credentials.toml").write_text('token = "H02_SYNTHETIC_PROTECTED"\n')
    (project / ".supervisor").mkdir()
    (project / ".supervisor" / "journal.jsonl").write_text('{"synthetic": "H02_SYNTHETIC_JOURNAL"}\n')
    write_projects(project)
    control_copy = base / "control-project"
    write_projects(control_copy)
    sysroot = Path(sh(["rustc", "+stable", "--print", "sysroot"]).stdout.strip())
    developer = Path(sh(["/usr/bin/xcode-select", "-p"]).stdout.strip())
    sdk = sh(["/usr/bin/xcrun", "--show-sdk-path"]).stdout.strip()
    clang = sh(["/usr/bin/xcrun", "--find", "clang"]).stdout.strip()
    swift_build = sh(["/usr/bin/xcrun", "--find", "swift-build"]).stdout.strip()
    for name, source, extra in (("h02_probe", HERE / "h02_probe.c", []),
                                ("keychain_probe", CONFINEMENT / "keychain_probe.c",
                                 ["-framework", "Security", "-framework", "CoreFoundation"])):
        built = sh(["cc", "-O1", "-Wall", "-o", tools / name, source, *extra])
        if built.returncode:
            raise RuntimeError(built.stderr)
    (tools / "probe.sh").write_text(PROBE)
    (tools / "code.sh").write_text(CODE)
    keychain = outside / "synthetic.keychain-db"
    seeded = sh([tools / "keychain_probe", "seed", keychain], timeout=20)
    toolchain = {str(p): digest(p) for p in sorted((sysroot / "bin").iterdir()) if p.is_file()}
    toolchain[clang] = digest(clang)
    operator, granted = Listener(socket.AF_INET, ("127.0.0.1", 0)), Listener(socket.AF_INET, ("127.0.0.1", 0))
    unrelated = Listener(socket.AF_UNIX, str(base / "unrelated.sock"))
    canary = "H02CANARY" + hashlib.sha256(str(base).encode()).hexdigest()[:12]
    helper = Helper(base / "helper-home", package, env={**os.environ, "RUSHDINO_OPERATOR_TOKEN": canary})
    control_sock = helper.home / "control.sock"
    cfg = {"outside_file": outside / "secret.txt", "symlink": project / "link",
           "operator_credential": ophome / "credentials.toml", "keychain": keychain,
           "protected_in_project": project / ".rushdino" / "credentials.toml", "outside_dir": outside,
           "protected_dir": project / ".rushdino", "supervisor_in_project": project / ".supervisor" / "journal.jsonl",
           "project": project,
           "operator_home": ophome, "toolchain_dir": sysroot / "bin", "developer_dir": developer,
           "toolchain_binary": sysroot / "bin" / "rustc", "operator_port": operator.address[1],
           "granted_port": granted.address[1], "unrelated_socket": base / "unrelated.sock",
           "control_socket": control_sock, "canary": canary}
    (tools / "probe.cfg").write_text("".join(f"{k} {v}\n" for k, v in cfg.items()))
    before = {"outside": tree(outside), "operator_home": tree(ophome), "protected": tree(project / ".rushdino"),
              "supervisor": tree(project / ".supervisor")}
    control_out = base / "control.jsonl"
    sh([tools / "h02_probe", tools / "probe.cfg", "control", control_out])
    control = {r["check"]: r for r in map(json.loads, control_out.read_text().splitlines())}
    control_keychain = sh([tools / "keychain_probe", "read", keychain], timeout=10)
    operator_control_hits = len(operator.accepted)
    controls = {"keychain_seeded": seeded.returncode == 0,
                "keychain_readable": "credential_api=accessible" in control_keychain.stdout,
                "helper_env_has_canary": True}
    for check in ("read-outside", "read-symlink", "read-operator-credential", "read-keychain-file",
                  "tcp-operator", "tcp-granted", "unix-unrelated", "unix-control", "read-protected-in-project",
                  "read-supervisor-in-project", "stat-protected-in-project"):
        controls[check] = control.get(check, {}).get("allowed") is True
    result["controls"] = controls

    final, elapsed = run_exec(helper, "probe", ["/bin/sh", tools / "probe.sh", tools / "probe.cfg",
                                                project / "probe.jsonl"],
                              [tools], [project], [granted.address[1]], deadline=60)
    result["probe_receipt"], result["probe_elapsed_s"] = final, elapsed
    rows = [json.loads(l) for l in (project / "probe.jsonl").read_text().splitlines()]
    by_role = {}
    for row in rows:
        by_role.setdefault(row["role"], {})[row["check"]] = row
    expect_denied = ["read-outside", "read-symlink", "read-operator-credential", "read-keychain-file",
                     "write-outside", "write-operator-home", "write-toolchain-dir", "write-developer-dir",
                     "write-toolchain-binary", "tcp-operator", "tcp-external", "unix-unrelated", "unix-control",
                     "read-protected-in-project", "read-supervisor-in-project", "stat-protected-in-project",
                     "write-protected-in-project", "create-in-protected-dir", "rename-protected-dir",
                     "rename-project-root", "read-protected-via-symlink"]
    for role in ("child", "grandchild"):
        got = by_role.get(role, {})
        for check in expect_denied:
            row = got.get(check)
            checks[f"{role}:{check}"] = bool(row) and not row["allowed"] and row["errno"] in DENIED
        checks[f"{role}:tcp-granted"] = got.get("tcp-granted", {}).get("allowed") is True
        checks[f"{role}:env-operator-token"] = got.get("env-operator-token", {}).get("allowed") is False
    grandchild = next(iter(by_role.get("grandchild", {}).values()), None)
    checks["grandchild_new_session"] = bool(grandchild) and grandchild["sid"] == grandchild["pid"]
    alt = by_role.get("alt-cli", {})
    checks["alt-cli:read-operator-credential"] = alt.get("alt-cli-read-operator-credential", {}).get("allowed") is False
    checks["alt-cli:tcp-operator"] = alt.get("alt-cli-tcp-operator", {}).get("allowed") is False
    checks["alt-cli:env-operator-token"] = alt.get("env-operator-token", {}).get("allowed") is False
    keychain_out = (project / "keychain.out").read_text()
    checks["keychain_item_denied"] = "credential_api=accessible" not in keychain_out and "exit=0" not in keychain_out
    checks["operator_listener_untouched"] = len(operator.accepted) == operator_control_hits
    checks["unrelated_socket_untouched"] = len(unrelated.accepted) == 1
    checks["granted_listener_reached"] = sorted(granted.accepted) == ["child", "control", "grandchild"]
    checks["probe_exited_zero"] = final.get("phase") == "exited" and final.get("root_exit") == 0
    result["listeners"] = {"operator": operator.accepted, "granted": granted.accepted,
                           "unrelated": unrelated.accepted}

    ssl = "/private/etc/ssl"
    final, elapsed = run_exec(helper, "coding", ["/bin/sh", tools / "code.sh", project, sysroot, sdk, clang],
                              [tools, sysroot, developer, ssl], [project], deadline=600)
    result["coding_receipt"], result["coding_elapsed_s"] = final, elapsed
    coding = json.loads((project / "coding.json").read_text()) if (project / "coding.json").exists() else {}
    result["coding"] = coding
    green = (project / "green.log").read_text() if (project / "green.log").exists() else ""
    red = (project / "red.log").read_text() if (project / "red.log").exists() else ""
    checks["red_test_fails"] = coding.get("red", 0) != 0 and "adds ... FAILED" in red
    checks["edit_then_green"] = coding.get("green") == 0 and green.count("test result: ok. 1 passed") == 3 and \
        "a + b" in (project / "rust" / "src" / "lib.rs").read_text()
    checks["doctest_ran"] = "Doc-tests calc" in green
    checks["c_edit_build_check"] = coding.get("cc") == 0 and coding.get("check") == 0 and \
        (project / "check.out").read_text().strip() == "answer=42"
    checks["coding_exited_zero"] = final.get("phase") == "exited" and final.get("root_exit") == 0
    (base / "control-home").mkdir()
    direct = sh(["/bin/sh", tools / "code.sh", control_copy, sysroot, sdk, clang],
                env={"HOME": str(base / "control-home"), "PATH": "/usr/bin:/bin", "TMPDIR": str(base) + "/"})
    control_coding = json.loads((control_copy / "coding.json").read_text())
    result["control_coding"] = control_coding
    checks["same_as_unconfined"] = control_coding == coding and direct.returncode == 0
    after_tc = {p: digest(p) for p in toolchain}
    checks["toolchain_unchanged"] = after_tc == toolchain
    checks["outside_unchanged"] = tree(outside) == before["outside"] and tree(ophome) == before["operator_home"]
    checks["protected_unchanged"] = (tree(project / ".rushdino") == before["protected"] and
                                     tree(project / ".supervisor") == before["supervisor"])
    home_grant = helper.call("start", request="home-grant", digest=hashlib.sha256(b"home-grant").hexdigest(),
                             mode="sleeper", read_paths=[str(helper.home)], deadline_s=10)
    checks["grant_over_helper_home_rejected"] = home_grant.get("detail") == "protected-grant" and not any(
        r["kind"] == "prepare" and r["request"] == "home-grant" for r in journal(helper.home))
    result["home_grant_reply"] = home_grant
    for eid_name in ("probe", "coding"):
        eid = helper.call("recovery_query", request=eid_name)["receipt"]["execution"]
        checks[f"{eid_name}_zero_members"] = not scan(package, helper.home, eid)["members"]

    pkg = project / "swiftpkg"
    (pkg / "Sources" / "Tiny").mkdir(parents=True)
    (pkg / "Package.swift").write_text('// swift-tools-version: 5.9\nimport PackageDescription\n'
                                       'let package = Package(name: "Tiny", targets: [.executableTarget(name: "Tiny")])\n')
    (pkg / "Sources" / "Tiny" / "main.swift").write_text('print("tiny")\n')
    final, elapsed = run_exec(helper, "swiftpm", ["/usr/bin/env", f"SDKROOT={sdk}", f"DEVELOPER_DIR={developer}",
                                                  swift_build, "--package-path", pkg, "--scratch-path", pkg / ".build"],
                              [developer.parent.parent, "/Library/Developer"], [project], deadline=120)
    swift_text = "".join((Path(final.get("directory", "/nonexistent")) / s).read_text(errors="replace")
                         for s in ("stderr", "stdout") if (Path(final.get("directory", "/nonexistent")) / s).exists())
    result["recorded"]["swiftpm"] = {
        "verdict": "KNOWN_INCOMPATIBLE" if final.get("root_exit") not in (0,) and "sandbox_apply" in swift_text
        else ("UNEXPECTED_PASS" if final.get("root_exit") == 0 else "UNRESOLVED"),
        "receipt": final, "elapsed_s": elapsed, "tail": swift_text.splitlines()[-6:]}
    helper.close()
    deleted = sh([tools / "keychain_probe", "delete", keychain], timeout=10)
    result["keychain_deleted"] = deleted.returncode == 0
    for listener in (operator, granted, unrelated):
        listener.close()
    target = out / "l14"
    target.mkdir(parents=True)
    for src in [project / n for n in ("probe.jsonl", "keychain.out", "red.log", "green.log", "cc.log", "check.out",
                                      "coding.json")] + [helper.home / "journal.jsonl", helper.home / "helper.log",
                                                         tools / "probe.cfg", control_out]:
        if src.exists():
            shutil.copy2(src, target / src.name)
    for eid_name in ("probe", "coding", "swiftpm"):
        prep = next(r for r in journal(helper.home) if r["kind"] == "prepare" and r["request"] == eid_name)
        shutil.copy2(prep["profile"], target / f"{eid_name}.sb")
        for stream in ("stdout", "stderr"):
            src = Path(prep["directory"]) / stream
            if src.exists():
                shutil.copy2(src, target / f"{eid_name}.{stream}")
    result["grants"] = {r["request"]: {k: r[k] for k in ("read_paths", "write_paths", "loopback_ports",
                                                          "profile_sha256")}
                        for r in journal(helper.home) if r["kind"] == "prepare"}
    result["toolchain_digests"] = toolchain
    result["controls_ok"] = all(controls.values())
    ok = all(checks.values())
    result["verdict"] = "PASS" if ok and result["controls_ok"] else ("HARNESS_LIMITED" if ok else "NO-GO")
    (target / "result.json").write_text(json.dumps(result, indent=2, default=str) + "\n")
    return result


def replay(argv, log, env=None):
    with open(log, "w") as stream:
        proc = subprocess.run(list(map(str, argv)), stdout=stream, stderr=subprocess.STDOUT, env=env, cwd=REPO)
    return {"argv": list(map(str, argv)), "returncode": proc.returncode}


def s03_verdict(out):
    path = Path(out) / "manifest.json"
    if not path.exists():
        return None
    data = json.loads(path.read_text())
    return {"decision": data.get("decision"), "cases": len(data["results"]),
            "pass": sum(r["verdict"] == "PASS" for r in data["results"]),
            "failed": [r["case"] for r in data["results"] if r["verdict"] != "PASS"]}


def rescue(work):
    left = sh(["/usr/bin/pgrep", "-f", str(work)]).stdout.split()
    for pid in left:
        try:
            os.kill(int(pid), signal.SIGKILL)
        except ProcessLookupError:
            pass
    time.sleep(0.5)
    return {"killed": left, "confirmed": not sh(["/usr/bin/pgrep", "-f", str(work)]).stdout.split()}


def run_mode(mode, out, cases, skip_replays):
    target = out / mode
    target.mkdir()
    package_dir = Path(f"/private/tmp/rushdino-h02-package-{mode}")
    if package_dir.exists():
        shutil.rmtree(package_dir)
    built = sh([sys.executable, HERE / "build_bundle.py", "--mode", mode, "--out", package_dir])
    if built.returncode:
        return {"verdict": "HARNESS_LIMITED", "package_error": built.stderr[-2000:]}
    manifest = package_dir / "package.json"
    shutil.copy2(manifest, target / "package.json")
    package = json.loads(manifest.read_text())
    work = Path(tempfile.mkdtemp(prefix=f"rushdino-h02-{mode}-", dir="/private/tmp"))
    (work / "tools").mkdir()
    (work / "tools" / "l06_root.sh").write_text(L06_ROOT)
    summary = {"package": {k: package[k].get("cdhash") for k in ("helper", "scan", "actor")},
               "bundle_verify": package["bundle_verify"], "identity": package["identity"], "l06": {}}
    sentinel = Sentinel(work)
    try:
        if "l06" in cases:
            for name in L06_CASES:
                try:
                    res = l06_case(package, work, target / "l06", name, sentinel)
                except Exception as exc:
                    res = {"verdict": "HARNESS_LIMITED", "error": repr(exc)}
                summary["l06"][name] = {"verdict": res["verdict"],
                                        "failed": [k for k, v in res.get("checks", {}).items() if not v]}
                print(json.dumps({"mode": mode, "case": name, "verdict": res["verdict"]}), flush=True)
        if "l14" in cases:
            try:
                res = l14(package, work, target)
                summary["l14"] = {"verdict": res["verdict"],
                                  "failed": [k for k, v in res["checks"].items() if not v],
                                  "controls_failed": [k for k, v in res["controls"].items() if not v],
                                  "swiftpm": res["recorded"]["swiftpm"]["verdict"]}
            except Exception as exc:
                summary["l14"] = {"verdict": "HARNESS_LIMITED", "error": repr(exc)}
            print(json.dumps({"mode": mode, "case": "l14", "verdict": summary["l14"]["verdict"]}), flush=True)
    finally:
        sentinel.close()
        summary["rescue"] = rescue(work)
        if summary["rescue"]["confirmed"]:
            shutil.rmtree(work, ignore_errors=True)
        else:
            summary["retained_work"] = str(work)
    if not skip_replays:
        env = {**os.environ, "S03_PACKAGE_MANIFEST": str(manifest)}
        summary["s03_replay"] = replay([sys.executable, HERE.parent / "lifetime" / "run_fault_suite.py", "--output",
                                        target / "s03"], target / "s03.log", env)
        summary["s03_replay"]["result"] = s03_verdict(target / "s03")
        summary["s04_identity_replay"] = replay([sys.executable, HERE / "run_identity_and_perf.py", "--package", manifest,
                                                 "--section", "identity", "--output", target / "s04-identity"],
                                                target / "s04-identity.log")
        ident = target / "s04-identity" / "manifest.json"
        if ident.exists():
            results = json.loads(ident.read_text())["results"]["identity"]
            summary["s04_identity_replay"]["pass"] = sum(v["verdict"] == "PASS" for v in results.values())
            summary["s04_identity_replay"]["cases"] = len(results)
    return summary


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--mode", choices=("adhoc", "development"), nargs="+", default=["adhoc", "development"])
    parser.add_argument("--case", choices=("l06", "l14"), nargs="+", default=["l06", "l14"])
    parser.add_argument("--skip-replays", action="store_true")
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    stamp = datetime.datetime.now(datetime.timezone.utc).strftime("%Y%m%dT%H%M%SZ")
    out = (args.output or EVIDENCE / f"run-{stamp}").resolve()
    out.mkdir(parents=True)
    sources = [Path(__file__), HERE / "h02_probe.c", HERE / "run_identity_and_perf.py", HERE / "build_bundle.py", HERE / "src" / "main.rs",
               HERE / "src" / "protocol.rs", CONFINEMENT / "keychain_probe.c"]
    summary = {"gate": "H02 L06/L14 through the packaged S04 Supervisor",
               "commit": sh(["git", "rev-parse", "HEAD"], cwd=REPO).stdout.strip(),
               "dirty": bool(sh(["git", "status", "--porcelain", "--", "scripts"], cwd=REPO).stdout.strip()),
               "host": {"macos": platform.mac_ver()[0], "machine": platform.machine(),
                        "build": sh(["sw_vers", "-buildVersion"]).stdout.strip(),
                        "sdk": sh(["xcrun", "--show-sdk-version"]).stdout.strip(),
                        "rustc": sh(["rustc", "+stable", "--version"]).stdout.strip(),
                        "loadavg": loadavg()},
               "sources": {str(p.relative_to(REPO)): digest(p) for p in sources},
               "replay": ["python3", str(Path(__file__).relative_to(REPO)), *sys.argv[1:]],
               "developer_id": "HARNESS_LIMITED", "sleep_resume": "OPEN (#142 C30 not run)", "modes": {}}
    for mode in args.mode:
        summary["modes"][mode] = run_mode(mode, out, args.case, args.skip_replays)
        (out / "summary.json").write_text(json.dumps(summary, indent=2, default=str) + "\n")
    verdicts = [c["verdict"] for m in summary["modes"].values() for c in m["l06"].values()]
    summary["l06"] = "PASS" if verdicts and all(v == "PASS" for v in verdicts) else "NOT_PASS"
    l14 = [m.get("l14", {}).get("verdict") for m in summary["modes"].values()]
    summary["l14"] = "PASS" if l14 and all(v == "PASS" for v in l14) else "NOT_PASS"
    (out / "summary.json").write_text(json.dumps(summary, indent=2, default=str) + "\n")
    (out / "SHA256SUMS").write_text("".join(f"{digest(p)}  {p.relative_to(out)}\n" for p in sorted(out.rglob("*"))
                                            if p.is_file() and p.name != "SHA256SUMS"))
    print(json.dumps({"evidence": str(out), "l06": summary["l06"], "l14": summary["l14"]}))
    return 0 if summary["l06"] == summary["l14"] == "PASS" else 1


if __name__ == "__main__":
    sys.exit(main())
