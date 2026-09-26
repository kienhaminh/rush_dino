#!/usr/bin/env python3
"""S04 runner: packaged helper identity cases and direct / Seatbelt / Seatbelt+Supervisor measurements."""

import argparse
import datetime
import hashlib
import json
import os
import platform
import secrets
import shutil
import signal
import statistics
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "label"))
sys.path.insert(0, str(HERE.parent / "supervisor"))
from controller import Unavailable, verify_helper  # noqa: E402
from gate2_support import REPO, profile  # noqa: E402
from protocol import request  # noqa: E402

TASK = "task-a"
WARM, FRESH, CONCURRENT = 30, 5, 30
BUILD_RUNS, BUILD_TARGET_SECONDS = 3, 10.0


def digest(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def loadavg():
    return subprocess.run(["/usr/sbin/sysctl", "-n", "vm.loadavg"], capture_output=True, text=True).stdout.strip()


def pct(values, q):
    values = sorted(values)
    if not values:
        return None
    k = (len(values) - 1) * q
    lo, hi = int(k), min(int(k) + 1, len(values) - 1)
    return values[lo] + (values[hi] - values[lo]) * (k - lo)


def summary(values):
    return {"n": len(values), "p50_ms": round(pct(values, 0.5) * 1000, 2), "p95_ms": round(pct(values, 0.95) * 1000, 2),
            "max_ms": round(max(values) * 1000, 2)} if values else {"n": 0}


def wait_file(path, timeout=10.0, size=0):
    deadline = time.perf_counter() + timeout
    while time.perf_counter() < deadline:
        try:
            if path.stat().st_size > size:
                return time.perf_counter()
        except FileNotFoundError:
            pass
        time.sleep(0.0005)
    return None


class Helper:
    def __init__(self, home, package, env=None):
        self.home, self.package = Path(home), package
        self.home.mkdir(parents=True, exist_ok=True)
        key = self.home / "supervisor.key"
        if not key.exists():
            key.write_bytes(secrets.token_bytes(32))
            key.chmod(0o600)
        self.key = key.read_bytes()
        (self.home / "faults").mkdir(exist_ok=True)
        started = time.perf_counter()
        self.verified = verify_helper(package)
        verified = time.perf_counter()
        log = open(self.home / "helper.log", "a")
        self.proc = subprocess.Popen([self.verified["path"], "--home", str(self.home), "--task", TASK,
                                      "--scan", package["scan"]["path"], "--actor", package["actor"]["path"],
                                      "--scan-sha256", package["scan"]["sha256"]],
                                     stdout=log, stderr=log, stdin=subprocess.DEVNULL, start_new_session=True,
                                     env=env)
        while True:
            try:
                self.gen = json.loads((self.home / "gen").read_text()) + 1 if (self.home / "gen").exists() else 1
                self.hello = self.raw("hello", server_gen=self.gen, timeout=1.0)
                break
            except OSError:
                if self.proc.poll() is not None or time.perf_counter() - started > 10:
                    raise RuntimeError("helper did not start")
                time.sleep(0.001)
        (self.home / "gen").write_text(json.dumps(self.gen))
        self.timing = {"verify_s": verified - started, "ready_s": time.perf_counter() - started}

    def raw(self, kind, timeout=10.0, **fields):
        return request(self.home / "control.sock", self.key, {"type": kind, "task": TASK, **fields}, timeout)

    def call(self, kind, **fields):
        return self.raw(kind, server_gen=self.gen, **fields)

    def launch(self, request_id, mode="sleeper", args=(), reads=(), writes=(), deadline=120):
        return self.call("start", request=request_id, digest=hashlib.sha256(request_id.encode()).hexdigest(),
                         mode=mode, args=list(args), read_paths=list(reads), write_paths=list(writes),
                         deadline_s=deadline)

    def stop(self, execution):
        started = time.perf_counter()
        version = self.call("status", execution=execution)["receipt"]["version"]
        self.call("stop", execution=execution, reason="cancel", expected_version=version)
        while time.perf_counter() - started < 10:
            receipt = self.call("status", execution=execution)["receipt"]
            if receipt["phase"] == "stopped":
                return time.perf_counter() - started, receipt["result"]
            time.sleep(0.005)
        return None, "timeout"

    def usage(self):
        out = subprocess.run(["/bin/ps", "-o", "rss=,time=", "-p", str(self.proc.pid)], capture_output=True,
                             text=True).stdout.split()
        minutes, seconds = out[1].split(":")
        return {"rss_mib": int(out[0]) / 1024, "cpu_s": int(minutes) * 60 + float(seconds)}

    def close(self):
        self.proc.kill()
        self.proc.wait()


def sandbox_profile(package, directory, reads=(), writes=()):
    text = profile(package["actor"]["path"], directory, f"org.rushdino.validation.label.bench{secrets.token_hex(6)}")
    for path in reads:
        text += f"(allow file-read* file-map-executable (subpath {json.dumps(path)}))\n"
    for path in writes:
        text += f"(allow file-read* file-write* (subpath {json.dumps(path)}))\n"
    return text


def spawn_unmanaged(package, mode, directory, sandbox, args=(), reads=(), writes=()):
    directory.mkdir(parents=True, exist_ok=True)
    argv = [package["actor"]["path"], mode, str(directory), *args]
    if sandbox:
        prof = directory.with_suffix(".sb")
        prof.write_text(sandbox_profile(package, directory, reads, writes))
        argv = ["/usr/bin/sandbox-exec", "-f", str(prof), *argv]
    out = open(directory / "stdout", "wb")
    env = {"PATH": "/usr/bin:/bin", "HOME": str(directory), "TMPDIR": str(directory) + "/"}
    return subprocess.Popen(argv, stdout=out, stderr=subprocess.DEVNULL, stdin=subprocess.DEVNULL,
                            start_new_session=True, cwd=directory, env=env)


def kill_group(proc):
    try:
        os.killpg(proc.pid, signal.SIGKILL)
    except ProcessLookupError:
        pass
    proc.wait()


def bench_launch(package, work):
    result = {"loadavg_before": loadavg()}
    for name, sandbox in (("direct", False), ("seatbelt", True)):
        values = []
        for i in range(WARM):
            directory = work / f"{name}-{i}"
            started = time.perf_counter()
            proc = spawn_unmanaged(package, "sleeper", directory, sandbox)
            ready = wait_file(directory / "identities.jsonl")
            kill_group(proc)
            if ready:
                values.append(ready - started)
        result[name] = summary(values)
    helper = Helper(work / "helper-warm", package)
    values, stops = [], []
    for i in range(WARM):
        started = time.perf_counter()
        receipt = helper.launch(f"warm-{i}")["receipt"]
        ready = wait_file(Path(receipt["directory"]) / "identities.jsonl")
        if ready:
            values.append(ready - started)
        elapsed, outcome = helper.stop(receipt["execution"])
        if elapsed is not None and outcome == "confirmed_stopped":
            stops.append(elapsed)
    result["supervisor_warm"] = summary(values)
    result["stop_one_task"] = summary(stops)
    helper.close()
    fresh, spawn = [], []
    for i in range(FRESH):
        started = time.perf_counter()
        helper = Helper(work / f"helper-fresh-{i}", package)
        receipt = helper.launch("fresh")["receipt"]
        ready = wait_file(Path(receipt["directory"]) / "identities.jsonl")
        if ready:
            fresh.append(ready - started)
        spawn.append(helper.timing["ready_s"])
        helper.stop(receipt["execution"])
        helper.close()
    result["supervisor_fresh"] = summary(fresh)
    result["helper_verify_and_start"] = summary(spawn)
    helpers = [Helper(work / "helper-a", package), Helper(work / "helper-b", package)]
    lat, stops2 = [], []

    def one(helper, i, out, stop_out):
        started = time.perf_counter()
        receipt = helper.launch(f"c-{i}")["receipt"]
        ready = wait_file(Path(receipt["directory"]) / "identities.jsonl")
        if ready:
            out.append(ready - started)
        elapsed, outcome = helper.stop(receipt["execution"])
        if elapsed is not None and outcome == "confirmed_stopped":
            stop_out.append(elapsed)

    for i in range(CONCURRENT):
        threads = [threading.Thread(target=one, args=(h, i, lat, stops2)) for h in helpers]
        for t in threads:
            t.start()
        for t in threads:
            t.join()
    result["supervisor_two_tasks"] = summary(lat)
    result["stop_two_tasks"] = summary(stops2)
    for helper in helpers:
        helper.close()
    result["loadavg_after"] = loadavg()
    return result


def bench_resources(package, work):
    helper = Helper(work / "helper-resources", package)
    time.sleep(2)
    idle_start = helper.usage()
    time.sleep(5)
    idle = helper.usage()
    receipts = [helper.launch(f"busy-{i}", mode="chatty")["receipt"] for i in range(2)]
    busy_start = helper.usage()
    started = time.perf_counter()
    samples = []
    while time.perf_counter() - started < 5:
        for receipt in receipts:
            helper.call("observe", execution=receipt["execution"], limit=16384)
        helper.call("heartbeat")
        samples.append(helper.usage()["rss_mib"])
        time.sleep(0.05)
    busy = helper.usage()
    for receipt in receipts:
        helper.stop(receipt["execution"])
    helper.close()
    return {"idle_rss_mib": idle["rss_mib"], "idle_cpu_s_per_s": (idle["cpu_s"] - idle_start["cpu_s"]) / 5,
            "busy_rss_max_mib": max(samples), "busy_cpu_s_per_s": (busy["cpu_s"] - busy_start["cpu_s"]) / 5,
            "loadavg": loadavg()}


def bench_throughput(package, work):
    target = 64 * 1024 * 1024
    result = {}
    for name, sandbox in (("direct", False), ("seatbelt", True)):
        directory = work / f"flood-{name}"
        started = time.perf_counter()
        proc = spawn_unmanaged(package, "flood", directory, sandbox)
        done = wait_file(directory / "stdout", timeout=60, size=target - 1)
        kill_group(proc)
        result[name] = {"mib_per_s": round(64 / (done - started), 1) if done else None}
    helper = Helper(work / "helper-flood", package)
    started = time.perf_counter()
    receipt = helper.launch("flood", mode="flood")["receipt"]
    done = wait_file(Path(receipt["directory"]) / "stdout", timeout=60, size=target - 1)
    elapsed, outcome = helper.stop(receipt["execution"])
    helper.close()
    result["supervisor"] = {"mib_per_s": round(64 / (done - started), 1) if done else None,
                            "stop_s": elapsed, "stop_result": outcome}
    return result


BUILD_SCRIPT = """#!/bin/sh
set -e
cd "$1"
for f in src/*.c; do "$2" -isysroot "$3" -O3 -c "$f" -o "obj/$(basename "$f" .c).o"; done
"$2" -isysroot "$3" obj/*.o -o app
./app > out.txt
"""


def write_project(root, files):
    (root / "src").mkdir(parents=True)
    (root / "obj").mkdir()
    for i in range(files):
        fns = [f"static unsigned long k{i}_{j}(unsigned long x){{unsigned long a=x;for(int t=0;t<{50 + j};t++)"
               f"{{a=a*6364136223846793005UL+1442695040888963407UL;a^=a>>{(j % 13) + 1};if(a&1)a+=t;else a-=t;}}"
               f"return a;}}" for j in range(40)]
        calls = "+".join(f"k{i}_{j}(x+{j})" for j in range(40))
        (root / "src" / f"f{i}.c").write_text("\n".join(fns) + f"\nunsigned long f{i}(unsigned long x){{return {calls};}}\n")
    decl = "\n".join(f"unsigned long f{i}(unsigned long);" for i in range(files))
    calls = "+".join(f"f{i}(n)" for i in range(files))
    (root / "src" / "main.c").write_text(f"#include <stdio.h>\n{decl}\nint main(void){{unsigned long n=7;"
                                        f"printf(\"%lu\\n\",{calls});return 0;}}\n")


def bench_build(package, work):
    clang = subprocess.check_output(["/usr/bin/xcrun", "--find", "clang"], text=True).strip()
    sdk = subprocess.check_output(["/usr/bin/xcrun", "--show-sdk-path"], text=True).strip()
    developer = subprocess.check_output(["/usr/bin/xcode-select", "-p"], text=True).strip()
    tools = work / "tools"
    tools.mkdir()
    script = tools / "build.sh"
    script.write_text(BUILD_SCRIPT)
    script.chmod(0o755)
    files, counter = 120, [0]

    def fresh_project():
        counter[0] += 1
        root = work / f"project-{counter[0]}"
        write_project(root, files)
        return root

    def direct():
        root = fresh_project()
        started = time.perf_counter()
        ok = subprocess.run(["/bin/sh", str(script), str(root), clang, sdk], capture_output=True).returncode == 0
        return time.perf_counter() - started, ok, (root / "out.txt").read_text().strip() if ok else None

    calibration = direct()
    while calibration[1] and calibration[0] < BUILD_TARGET_SECONDS:
        files = int(files * BUILD_TARGET_SECONDS * 1.15 / calibration[0]) + 1
        calibration = direct()
    reads = [developer, str(tools)]
    runs = {"direct": [], "seatbelt": [], "supervisor": []}
    helper = Helper(work / "helper-build", package)
    for i in range(BUILD_RUNS):
        runs["direct"].append(direct())
        root = fresh_project()
        directory = work / f"build-seatbelt-{i}"
        started = time.perf_counter()
        proc = spawn_unmanaged(package, "exec", directory, True, ["/bin/sh", str(script), str(root), clang, sdk],
                               reads, [str(root)])
        code = proc.wait()
        runs["seatbelt"].append((time.perf_counter() - started, code == 0,
                                 (root / "out.txt").read_text().strip() if code == 0 else None))
        root = fresh_project()
        started = time.perf_counter()
        receipt = helper.launch(f"build-{i}", mode="exec", args=["/bin/sh", str(script), str(root), clang, sdk],
                                reads=reads, writes=[str(root)])["receipt"]
        while helper.call("status", execution=receipt["execution"])["receipt"]["phase"] in ("launched", "running"):
            time.sleep(0.05)
        final = helper.call("status", execution=receipt["execution"])["receipt"]
        out = root / "out.txt"
        runs["supervisor"].append((time.perf_counter() - started, final.get("root_exit") == 0 and out.exists(),
                                   out.read_text().strip() if out.exists() else None))
    helper.close()
    medians = {k: statistics.median(t for t, ok, _ in v) for k, v in runs.items()}
    return {"files": files, "calibration_s": calibration[0], "runs": runs,
            "medians_s": medians, "all_ok": all(ok for v in runs.values() for _, ok, _ in v),
            "same_output": len({o for v in runs.values() for _, _, o in v}) == 1,
            "overhead_vs_direct": {k: medians[k] / medians["direct"] - 1 for k in ("seatbelt", "supervisor")},
            "loadavg": loadavg()}


def copy_package(package, work, name):
    root = work / name
    bundle = Path(package["bundle"])
    shutil.copytree(bundle, root / bundle.name, symlinks=True)
    moved = json.loads(json.dumps(package))
    for key in ("helper", "scan", "actor"):
        moved[key]["path"] = package[key]["path"].replace(str(bundle), str(root / bundle.name))
    return moved


def controller_start(package, home, env=None):
    home.mkdir(parents=True)
    (home / "supervisor.key").write_bytes(secrets.token_bytes(32))
    (home / "faults").mkdir()
    manifest = home.parent / (home.name + "-package.json")
    manifest.write_text(json.dumps(package))
    return home, manifest


def run_controller(home, manifest, env=None):
    proc = subprocess.run([sys.executable, str(HERE.parent / "supervisor" / "controller.py"), "--home", str(home),
                           "--task", TASK, "--scan", "/nonexistent", "--actor", "/nonexistent",
                           "--package-manifest", str(manifest)], input='{"op": "info"}\n', capture_output=True,
                          text=True, timeout=30, env=env)
    lines = [json.loads(l) for l in proc.stdout.splitlines() if l.startswith("{")]
    return lines


def helper_pids(home):
    out = subprocess.run(["/usr/bin/pgrep", "-f", f"rushdino-supervisor-probe --home {home} "], capture_output=True,
                         text=True).stdout
    return [int(p) for p in out.split()]


def identity_cases(package, work):
    results = {}

    def unavailable(name, mutate, expect):
        pkg = copy_package(package, work, name)
        mutate(pkg)
        home, manifest = controller_start(pkg, work / f"{name}-home")
        lines = run_controller(home, manifest)
        ready = lines[0] if lines else {}
        spawned = helper_pids(home)
        for pid in spawned:
            os.kill(pid, signal.SIGKILL)
        journal = home / "journal.jsonl"
        prepares = sum('"kind":"prepare"' in l for l in journal.read_text().splitlines()) if journal.exists() else 0
        ok = (ready.get("ready") is False and ready.get("error") == "sandbox_unavailable" and
              expect in ready.get("detail", "") and prepares == 0 and not (home / "domains").exists())
        results[name] = {"verdict": "PASS" if ok else "NO-GO", "ready": ready, "helper_started": bool(spawned),
                         "prepares": prepares}

    def replace_helper(pkg):
        shutil.copyfile("/usr/bin/true", pkg["helper"]["path"])

    def modify_helper(pkg):
        path = Path(pkg["helper"]["path"])
        data = bytearray(path.read_bytes())
        data[len(data) // 2] ^= 0xFF
        path.write_bytes(bytes(data))

    def remove_helper(pkg):
        Path(pkg["helper"]["path"]).unlink()

    def relative_helper(pkg):
        pkg["helper"]["path"] = "rushdino-supervisor-probe"

    unavailable("replaced-helper", replace_helper, "helper-signature")
    unavailable("modified-helper", modify_helper, "helper-signature")
    unavailable("missing-helper", remove_helper, "helper-missing")
    unavailable("path-helper", relative_helper, "helper-missing")

    home, manifest = controller_start(package, work / "protocol-mismatch-home")
    (home / "faults" / "helper-protocol-mismatch").touch()
    lines = run_controller(home, manifest)
    for pid in helper_pids(home):
        os.kill(pid, signal.SIGKILL)
    ready = lines[0] if lines else {}
    journal = (home / "journal.jsonl").read_text() if (home / "journal.jsonl").exists() else ""
    results["protocol-mismatch"] = {
        "verdict": "PASS" if ready.get("error") == "sandbox_unavailable" and "protocol-mismatch" in ready.get(
            "detail", "") and '"kind":"prepare"' not in journal else "NO-GO", "ready": ready}

    def replace_scanner(pkg):
        shutil.copyfile("/usr/bin/true", pkg["scan"]["path"])

    unavailable("replaced-scanner-before-start", replace_scanner, "helper-signature")

    pkg = copy_package(package, work, "replaced-scanner-running")
    helper = Helper(work / "replaced-scanner-running-home", pkg)
    replace_scanner(pkg)
    reply = helper.launch("r1")
    helper.close()
    results["replaced-scanner-running"] = {"verdict": "PASS" if reply.get("error") == "sandbox_unavailable" and
                                           reply.get("detail") == "scanner-mismatch" else "NO-GO", "reply": reply}

    fake = work / "fake-path"
    fake.mkdir()
    marker = work / "fake-path-used"
    for name in ("label_scan", "sandbox-exec", "codesign", "ps", "true"):
        (fake / name).write_text(f"#!/bin/sh\ntouch {marker}\nexit 0\n")
        (fake / name).chmod(0o755)
    env = {**os.environ, "PATH": f"{fake}:{os.environ.get('PATH', '')}"}
    home, manifest = controller_start(package, work / "path-home")
    lines = run_controller(home, manifest, env)
    for pid in helper_pids(home):
        os.kill(pid, signal.SIGKILL)
    helper = Helper(work / "path-helper-home", package, env=env)
    receipt = helper.launch("r1")["receipt"]
    wait_file(Path(receipt["directory"]) / "identities.jsonl")
    stopped = helper.stop(receipt["execution"])
    helper.close()
    ok = (lines and lines[0].get("ready") is True and stopped[1] == "confirmed_stopped" and not marker.exists())
    results["path-untrusted"] = {"verdict": "PASS" if ok else "NO-GO", "controller": lines[:1],
                                 "stop": stopped, "fake_used": marker.exists()}

    for name, host in (("unsupported-host-version", "25.6/arm64"), ("unsupported-host-arch", "26.5.2/x86_64")):
        home, manifest = controller_start(package, work / f"{name}-home")
        lines = run_controller(home, manifest, {**os.environ, "RUSHDINO_S04_HOST_OVERRIDE": host})
        spawned = helper_pids(home)
        for pid in spawned:
            os.kill(pid, signal.SIGKILL)
        ready = lines[0] if lines else {}
        results[name] = {"verdict": "PASS" if ready.get("error") == "sandbox_unavailable" and "unsupported-host" in
                         ready.get("detail", "") and not spawned and not (home / "journal.jsonl").exists() else "NO-GO",
                         "injected_host": host, "ready": ready, "helper_started": bool(spawned)}

    helper = Helper(work / "verified-home", package)
    reads, writes = ["/usr/share"], [str(work / "verified-grant")]
    (work / "verified-grant").mkdir()
    receipt = helper.launch("r1", reads=reads, writes=writes)["receipt"]
    ready = wait_file(Path(receipt["directory"]) / "identities.jsonl")
    stopped = helper.stop(receipt["execution"])
    helper.close()
    prepare = next(json.loads(l)["r"] for l in (helper.home / "journal.jsonl").read_text().splitlines()
                   if json.loads(l)["r"]["kind"] == "prepare")
    policy_ok = (prepare.get("profile_sha256") == digest(prepare["profile"]) and prepare.get("read_paths") == reads
                 and prepare.get("write_paths") == writes)
    results["verified-helper"] = {"verdict": "PASS" if ready and stopped[1] == "confirmed_stopped" and policy_ok
                                  else "NO-GO", "verified": helper.verified, "hello": helper.hello,
                                  "timing": helper.timing, "stop": stopped,
                                  "policy_identity": {k: prepare.get(k) for k in ("profile", "profile_sha256",
                                                                                   "read_paths", "write_paths")}}
    return results


def rescue(work):
    for pid in subprocess.run(["/usr/bin/pgrep", "-f", str(work)], capture_output=True, text=True).stdout.split():
        try:
            os.kill(int(pid), signal.SIGKILL)
        except ProcessLookupError:
            pass
    time.sleep(0.5)
    left = subprocess.run(["/usr/bin/pgrep", "-f", str(work)], capture_output=True, text=True).stdout.split()
    return {"confirmed": not left, "left": left}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--package", required=True, help="package.json from package.py")
    parser.add_argument("--section", choices=("all", "identity", "launch", "resources", "throughput", "build"),
                        nargs="+", default=["all"])
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    package = json.loads(Path(args.package).read_text())
    stamp = datetime.datetime.now(datetime.timezone.utc).strftime("%Y%m%dT%H%M%S%fZ")
    out = (args.output or REPO / ".scratch/seatbelt-supervisor/validation/s04" / f"{package['mode']}-{stamp}").resolve()
    out.mkdir(parents=True)
    work = Path(tempfile.mkdtemp(prefix="rushdino-s04-", dir="/private/tmp"))
    sections = ("identity", "launch", "resources", "throughput", "build") if "all" in args.section else args.section
    manifest = {"gate": "S04 packaged Supervisor", "package": package,
                "host": {"macos": platform.mac_ver()[0], "machine": platform.machine(),
                         "build": subprocess.check_output(["sw_vers", "-buildVersion"], text=True).strip(),
                         "sdk": subprocess.check_output(["xcrun", "--show-sdk-version"], text=True).strip(),
                         "cpu": subprocess.check_output(["/usr/sbin/sysctl", "-n", "machdep.cpu.brand_string"],
                                                        text=True).strip()},
                "sources": {p.name: digest(p) for p in [Path(__file__), HERE.parent / "supervisor" / "controller.py",
                                                        HERE.parent / "supervisor" / "protocol.py",
                                                        HERE.parent / "label" / "gate2_support.py"]},
                "replay": ["python3", str(Path(__file__)), *sys.argv[1:]], "results": {}}
    try:
        for section in sections:
            print(json.dumps({"section": section, "loadavg": loadavg()}), flush=True)
            fn = {"identity": identity_cases, "launch": bench_launch, "resources": bench_resources,
                  "throughput": bench_throughput, "build": bench_build}[section]
            (work / section).mkdir()
            manifest["results"][section] = fn(package, work / section)
            (out / "manifest.json").write_text(json.dumps(manifest, indent=2, default=str) + "\n")
    finally:
        manifest["cleanup"] = rescue(work)
        (out / "manifest.json").write_text(json.dumps(manifest, indent=2, default=str) + "\n")
        (out / "SHA256SUMS").write_text("".join(f"{digest(p)}  {p.relative_to(out)}\n"
                                                for p in sorted(out.rglob("*")) if p.is_file() and p.name != "SHA256SUMS"))
        if manifest["cleanup"]["confirmed"]:
            shutil.rmtree(work, ignore_errors=True)
    print(json.dumps({"evidence": str(out), "sections": list(manifest["results"])}))


if __name__ == "__main__":
    sys.exit(main())
