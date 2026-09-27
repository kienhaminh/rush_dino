#!/usr/bin/env python3
"""Build and sign a disposable S04 bundle: native Supervisor, label scanner and fixture workload."""

import argparse
import hashlib
import json
import plistlib
import shutil
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
LABEL = HERE.parent / "membership"
BUNDLE_ID = "org.rushdino.validation.s04"


def run(argv, **kwargs):
    return subprocess.run(list(map(str, argv)), capture_output=True, text=True, check=True, **kwargs)


def sha256(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def development_identity():
    out = run(["/usr/bin/security", "find-identity", "-v", "-p", "codesigning"]).stdout
    for line in out.splitlines():
        if '"Apple Development:' in line:
            return line.split('"')[1]
    raise SystemExit("no Apple Development identity")


def sign(path, identifier, mode, identity):
    argv = ["/usr/bin/codesign", "--force", "-i", identifier]
    if mode == "development":
        argv += ["--options", "runtime", "--timestamp=none", "-s", identity]
    else:
        argv += ["-s", "-"]
    run([*argv, path])


def describe(path):
    info = subprocess.run(["/usr/bin/codesign", "-dvvv", str(path)], capture_output=True, text=True).stderr
    fields = dict(line.split("=", 1) for line in info.splitlines() if "=" in line and not line.startswith("#"))
    requirement = run(["/usr/bin/codesign", "-d", "-r-", path]).stdout.strip()
    requirement = requirement.split("=>", 1)[1].strip() if "=>" in requirement else requirement
    return {"path": str(path), "sha256": sha256(path), "cdhash": fields.get("CDHash"),
            "identifier": fields.get("Identifier"), "flags": fields.get("CodeDirectory v", ""),
            "authority": [l.split("=", 1)[1] for l in info.splitlines() if l.startswith("Authority=")],
            "team": fields.get("TeamIdentifier"), "requirement": requirement}


def build(out, mode):
    out = Path(out).resolve()
    out.mkdir(parents=True, exist_ok=True)
    identity = development_identity() if mode == "development" else None
    run(["cargo", "build", "--offline", "--release", "--target-dir", out / "cargo-target",
         "--manifest-path", HERE / "Cargo.toml"])
    contents = out / "RushDinoS04.app" / "Contents"
    if contents.parent.exists():
        shutil.rmtree(contents.parent)
    (contents / "MacOS").mkdir(parents=True)
    (contents / "Helpers").mkdir()
    helper = contents / "MacOS" / "rushdino-supervisor-probe"
    shutil.copy2(out / "cargo-target" / "release" / "rushdino-supervisor-probe", helper)
    scan, actor = contents / "Helpers" / "label_scan", contents / "Helpers" / "label_workload"
    for source, binary in [(LABEL / "label_scan.c", scan), (LABEL / "label_workload.c", actor)]:
        run(["cc", "-O1", "-Wall", "-Wextra", "-o", binary, source, "-lbsm"])
    (contents / "Info.plist").write_bytes(plistlib.dumps({
        "CFBundleIdentifier": BUNDLE_ID, "CFBundleExecutable": helper.name, "CFBundleName": "RushDinoS04",
        "CFBundlePackageType": "APPL", "CFBundleShortVersionString": "0.1", "LSUIElement": True}))
    sign(scan, BUNDLE_ID + ".label-scan", mode, identity)
    sign(actor, BUNDLE_ID + ".label-workload", mode, identity)
    sign(helper, BUNDLE_ID, mode, identity)
    sign(contents.parent, BUNDLE_ID, mode, identity)
    strict = subprocess.run(["/usr/bin/codesign", "--verify", "--strict", "--deep", str(contents.parent)],
                            capture_output=True, text=True)
    manifest = {"mode": mode, "identity": identity, "bundle": str(contents.parent),
                "bundle_verify": {"returncode": strict.returncode, "stderr": strict.stderr.strip()},
                "helper": describe(helper), "scan": describe(scan), "actor": describe(actor),
                "sources": {p.name: sha256(p) for p in [HERE / "Cargo.toml", HERE / "src" / "main.rs",
                                                        HERE / "src" / "protocol.rs", LABEL / "label_scan.c",
                                                        LABEL / "label_workload.c", Path(__file__)]},
                "rustc": run(["rustc", "--version"]).stdout.strip(),
                "cc": run(["cc", "--version"]).stdout.splitlines()[0]}
    (out / "package.json").write_text(json.dumps(manifest, indent=2) + "\n")
    return manifest


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--mode", choices=("adhoc", "development"), required=True)
    parser.add_argument("--out", required=True)
    args = parser.parse_args()
    manifest = build(args.out, args.mode)
    print(json.dumps({"package": str(Path(args.out).resolve() / "package.json"),
                      "helper_cdhash": manifest["helper"]["cdhash"], "verify": manifest["bundle_verify"]}))


if __name__ == "__main__":
    sys.exit(main())
