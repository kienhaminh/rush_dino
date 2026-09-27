"""Evidence and disposable-process support for the Gate 2 runner."""

import gzip
import hashlib
import json
import os
import secrets
import shutil
import signal
import subprocess
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[2]
STOP_SECONDS = 5
OBSERVE_SECONDS = 5


def digest(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def write_json(path, value):
    Path(path).write_text(json.dumps(value, indent=2) + "\n")


def json_lines(path, strict=False):
    if not Path(path).exists():
        return []
    data = Path(path).read_text()
    lines = data.splitlines()
    if data and not data.endswith("\n"):
        if strict:
            raise RuntimeError(f"incomplete final JSON record: {path}")
        lines = lines[:-1]
    return [json.loads(line) for line in lines if line.strip()]


def token_csv(token):
    if len(token) != 8 or not all(isinstance(n, int) and 0 <= n < 2**32 for n in token):
        raise ValueError("invalid audit token")
    return ",".join(map(str, token))


def effect(path):
    p = Path(path) / "effect"
    return {"bytes": p.stat().st_size, "sha256": digest(p)} if p.exists() else {"bytes": 0, "sha256": None}


def profile(binary, directory, label, children=False):
    quote = lambda value: json.dumps(str(value))
    return f'''(version 1)
(deny default)
(allow process-fork)
(allow process-exec*)
(allow sysctl-read)
(allow signal (target self){" (target children)" if children else ""})
(allow file-read-metadata)
(allow file-read-data (literal "/"))
(allow file-read* file-map-executable
  (subpath "/System") (subpath "/usr") (subpath "/bin") (subpath "/sbin")
  (subpath "/dev") (subpath "/private/var/select")
  (literal {quote(binary)}) (subpath {quote(directory)}))
(allow file-write* (subpath {quote(directory)}) (literal "/dev/null"))
(allow mach-lookup (global-name {quote(label)}))
'''


class Run:
    def __init__(self, out, work):
        self.out, self.work = Path(out), Path(work)
        self.domains, self.owned, self.files = [], [], []
        self.extra_tokens = []
        self.scan = self.work / "label_scan"
        self.actor = self.work / "label_workload"
        (self.work / "tmp").mkdir()
        self.env = {**os.environ, "RUSHDINO_HOME": str(self.work / "runtime"),
                    "TMPDIR": str(self.work / "tmp") + "/",
                    "CLANG_MODULE_CACHE_PATH": str(self.work / "module-cache"),
                    "SWIFTPM_MODULECACHE_OVERRIDE": str(self.work / "module-cache")}
        self.commands = self.out / "commands.jsonl"
        self.samples = self.out / "samples.jsonl"

    def record(self, path, value):
        with Path(path).open("a") as stream:
            stream.write(json.dumps({"monotonic": time.monotonic(), **value}) + "\n")

    def command(self, argv, timeout=10):
        argv = list(map(str, argv))
        started = time.monotonic()
        result = subprocess.run(argv, capture_output=True, text=True, timeout=timeout, env=self.env, cwd=self.work)
        self.record(self.commands, {"argv": argv, "elapsed": time.monotonic() - started,
                                  "returncode": result.returncode, "stdout": result.stdout, "stderr": result.stderr})
        return result

    def build(self):
        prebuilt = os.environ.get("LABEL_PREBUILT_SCAN"), os.environ.get("LABEL_PREBUILT_ACTOR")
        if all(prebuilt):
            self.scan, self.actor = Path(prebuilt[0]), Path(prebuilt[1])
            return {p.name: digest(p) for p in (self.scan, self.actor)}
        for source, binary in [("label_scan.c", self.scan), ("label_workload.c", self.actor)]:
            result = self.command(["cc", "-O1", "-Wall", "-Wextra", "-o", binary, HERE / source, "-lbsm"])
            if result.returncode:
                raise RuntimeError(f"build failed: {source}: {result.stderr}")
        return {p.name: digest(p) for p in (self.scan, self.actor)}

    def rows(self, domain, pids=None):
        args = list(map(str, sorted(set(pids)))) if pids else ["all"]
        result = self.command([self.scan, domain["label"], domain["control"], *args])
        if result.returncode:
            raise RuntimeError(f"scanner failed: {result.stdout} {result.stderr}")
        rows = [json.loads(line) for line in result.stdout.splitlines() if line]
        self.record(self.samples, {"domain": domain["name"], "operation": "scan", "rows": rows})
        return rows

    def identities(self, domain, strict=False):
        rows = json_lines(Path(domain["directory"]) / "identities.jsonl", strict=strict)
        unique = {}
        for row in rows:
            token = row["token"]
            token_csv(token)
            if token[5] != row["pid"] or token[7] != row["pidversion"]:
                raise RuntimeError("fixture identity inconsistent")
            unique[tuple(token)] = row
        return list(unique.values())

    def status(self, token):
        result = self.command([self.actor, "status", token_csv(token)])
        rows = [json.loads(line) for line in result.stdout.splitlines() if line.startswith("{")]
        if not rows:
            return {"state": "unknown", "returncode": result.returncode}
        return rows[-1]

    def send(self, token, sig):
        return self.command([self.actor, "signal", token_csv(token), str(int(sig))])

    def prepare(self, name, mode, extra=(), confined=True, children=False):
        directory = self.work / name
        directory.mkdir()
        nonce = secrets.token_hex(12)
        domain = {"name": name, "nonce": nonce, "label": f"org.rushdino.validation.label.{nonce}",
                  "control": f"org.rushdino.validation.control.{nonce}", "t0": int(time.time()),
                  "directory": str(directory), "mode": mode, "confined": confined}
        prof = self.out / f"{name}.sb"
        prof.write_text(profile(self.actor, directory, domain["label"], children))
        domain["profile"] = str(prof)
        domain["profile_sha256"] = digest(prof)
        argv = [str(self.actor), mode, str(directory), *map(str, extra)]
        domain["argv"] = ["/usr/bin/sandbox-exec", "-f", str(prof), *argv] if confined else argv
        self.domains.append(domain)
        write_json(self.out / f"{name}-domain.json", domain)
        return domain

    def launch(self, domain):
        directory = Path(domain["directory"])
        stdout, stderr = (directory / "stdout.jsonl").open("w"), (directory / "stderr.txt").open("w")
        self.files.extend([stdout, stderr])
        proc = subprocess.Popen(domain["argv"], stdout=stdout, stderr=stderr, stdin=subprocess.DEVNULL,
                                start_new_session=True, env=self.env, cwd=directory)
        self.owned.append(proc)
        domain["root_pid"] = proc.pid
        self.record(self.commands, {"argv": domain["argv"], "spawned_pid": proc.pid})
        return proc

    def ready(self, domain, effects=True):
        deadline = time.monotonic() + 5
        while time.monotonic() < deadline:
            if self.identities(domain) and (not effects or effect(domain["directory"])["bytes"] > 0):
                return
            time.sleep(0.025)
        raise RuntimeError(f"fixture not ready: {domain['name']}: " +
                           (Path(domain["directory"]) / "stderr.txt").read_text())

    def start(self, name, mode="sleeper", extra=(), confined=True, children=False, effects=True):
        domain = self.prepare(name, mode, extra, confined, children)
        self.launch(domain)
        self.ready(domain, effects)
        return domain

    def membership(self, domain, negative):
        identities = self.identities(domain)
        rows = self.rows(domain, [r["pid"] for r in identities] + [r["pid"] for r in negative])
        by_pid = {row["pid"]: row for row in rows}
        errors = []
        live = 0
        for identity in identities:
            row = by_pid[identity["pid"]]
            if row["class"] == "gone":
                continue
            if row.get("pidversion") != identity["pidversion"]:
                errors.append({"identity": identity, "row": row, "reason": "generation-or-inspection"})
            elif row["class"] != "member":
                errors.append({"identity": identity, "row": row, "reason": "not-member"})
            else:
                live += 1
        for identity in negative:
            row = by_pid[identity["pid"]]
            if row["class"] != "foreign":
                errors.append({"identity": identity, "row": row, "reason": "negative-control"})
        return {"live_members": live, "errors": errors, "rows": rows}

    def stop(self, domain):
        argv = [str(self.scan), domain["label"], domain["control"], "stop", str(domain["t0"])]
        started = time.monotonic()
        effects = [{"t": 0, "effect": effect(domain["directory"])}]
        stdout_path = self.out / (domain["name"] + "-stop.stdout.jsonl")
        stderr_path = self.out / (domain["name"] + "-stop.stderr.jsonl")
        with stdout_path.open("w") as out, stderr_path.open("w") as err:
            proc = subprocess.Popen(argv, stdout=out, stderr=err, env=self.env)
            self.owned.append(proc)
            while proc.poll() is None:
                elapsed = time.monotonic() - started
                effects.append({"t": elapsed, "effect": effect(domain["directory"])})
                if elapsed > 8:
                    proc.kill()
                    proc.wait()
                    raise RuntimeError("scanner exceeded outer timeout")
                time.sleep(0.02)
        elapsed = time.monotonic() - started
        rows = json_lines(stdout_path)
        terminal = next((row for row in reversed(rows) if "stop" in row), {})
        self.record(self.commands, {"argv": argv, "returncode": proc.returncode, "elapsed": elapsed,
                                   "stdout_file": stdout_path.name, "stderr_file": stderr_path.name})
        self.record(self.samples, {"domain": domain["name"], "operation": "stop", "effects": effects})
        return {"returncode": proc.returncode, "wall_seconds": elapsed, "effects_during_stop": effects, **terminal}

    def observe(self, domain, others, seconds=OBSERVE_SECONDS):
        started = time.monotonic()
        baseline = effect(domain["directory"])
        initial = [effect(d["directory"]) for d in others]
        observations = []
        while time.monotonic() - started < seconds:
            sample = {"t": time.monotonic() - started, "effect": effect(domain["directory"]),
                      "others": [effect(d["directory"]) for d in others]}
            observations.append(sample)
            time.sleep(0.1)
        final = [effect(d["directory"]) for d in others]
        observations.append({"t": time.monotonic() - started, "effect": effect(domain["directory"]),
                             "others": final})
        rows = self.rows(domain)
        statuses = [{"identity": row, **self.status(row["token"])} for row in self.identities(domain)]
        observations.append({"t": time.monotonic() - started, "effect": effect(domain["directory"]),
                             "others": [effect(d["directory"]) for d in others]})
        return {"baseline": baseline, "samples": observations, "seconds": time.monotonic() - started,
                "effect_stable": all(row["effect"] == baseline for row in observations),
                "other_effects_continue": all(b["bytes"] > a["bytes"] for a, b in zip(initial, final)),
                "members_left": [r for r in rows if r["class"] == "member"],
                "identity_statuses": statuses,
                "identities_gone": all(row.get("state") in ("gone", "reused") for row in statuses)}

    def cleanup(self):
        rescued, failures = [], []
        for attempt in range(3):
            active = 0
            for domain in reversed(self.domains):
                try:
                    for row in self.identities(domain):
                        state = self.status(row["token"]).get("state")
                        if state not in ("gone", "reused"):
                            active += 1
                            result = self.send(row["token"], signal.SIGKILL)
                            rescued.append({"attempt": attempt, "domain": domain["name"], "identity": row,
                                            "returncode": result.returncode})
                except Exception as exc:
                    failures.append({"domain": domain["name"], "error": repr(exc)})
            if not active:
                break
            time.sleep(0.05)
        for proc in self.owned:
            try:
                proc.wait(timeout=2)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait(timeout=2)
                rescued.append({"pid": proc.pid, "kind": "unreaped direct-child bootstrap rescue"})
        for domain in self.domains:
            try:
                remaining = [row for row in self.identities(domain, strict=True)
                             if self.status(row["token"]).get("state") not in ("gone", "reused")]
                if remaining:
                    failures.append({"domain": domain["name"], "remaining": remaining})
            except Exception as exc:
                failures.append({"domain": domain["name"], "error": repr(exc)})
            target = self.out / "fixtures" / domain["name"]
            if not target.exists():
                shutil.copytree(domain["directory"], target)
        for stream in self.files:
            stream.close()
        return {"confirmed": not failures, "rescue": rescued, "failures": failures}


def compress_logs(directory):
    compressed = []
    for path in sorted(Path(directory).rglob("*")):
        if path.is_file() and path.suffix in (".jsonl", ".txt") and path.stat().st_size >= 16384:
            original_hash, size = digest(path), path.stat().st_size
            target = path.with_name(path.name + ".gz")
            with path.open("rb") as source, target.open("wb") as stream:
                with gzip.GzipFile(filename="", fileobj=stream, mode="wb", mtime=0) as archive:
                    shutil.copyfileobj(source, archive)
            compressed.append({"original": str(path.relative_to(directory)),
                               "archive": str(target.relative_to(directory)),
                               "uncompressed_bytes": size, "uncompressed_sha256": original_hash})
            path.unlink()
    return compressed
