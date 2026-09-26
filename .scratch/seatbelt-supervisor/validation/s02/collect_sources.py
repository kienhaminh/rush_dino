#!/usr/bin/env python3
"""Record read-only source provenance; this is not a lifetime qualification probe."""

import argparse
import hashlib
import json
import platform
import subprocess
import urllib.request
from datetime import datetime, timezone
from pathlib import Path

REVISION = "f6217f891ac0bb64f3d375211650a4c1ff8ca1ea"
XNU_PATHS = (
    "bsd/kern/kern_event.c",
    "bsd/kern/sys_coalition.c",
    "osfmk/kern/coalition.c",
    "bsd/kern/kern_exec.c",
    "bsd/kern/kern_fork.c",
    "bsd/kern/kern_exit.c",
    "bsd/sys/proc_internal.h",
    "bsd/sys/ptrace.h",
    "bsd/sys/spawn.h",
    "libsyscall/wrappers/libproc/libproc.h",
)
SDK_PATHS = (
    "usr/include/EndpointSecurity/ESClient.h",
    "usr/include/EndpointSecurity/ESTypes.h",
    "usr/include/sys/event.h",
    "usr/include/sys/ptrace.h",
    "usr/include/sys/spawn.h",
    "usr/share/man/man2/ptrace.2",
)
MAN_PATHS = (
    "/usr/share/man/man1/sandbox-exec.1",
    "/usr/share/man/man5/launchd.plist.5",
    "/usr/share/man/man7/sandbox.7",
)


def command(*argv):
    return subprocess.check_output(argv, text=True, timeout=15).strip()


def digest(data):
    return {"sha256": hashlib.sha256(data).hexdigest(), "bytes": len(data)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    sdk = Path(command("xcrun", "--show-sdk-path"))
    sources = []
    for path in XNU_PATHS:
        url = f"https://raw.githubusercontent.com/apple-oss-distributions/xnu/{REVISION}/{path}"
        with urllib.request.urlopen(url, timeout=30) as response:
            sources.append({"kind": "upstream", "path": path, "url": url,
                            **digest(response.read())})
    for path in [*(sdk / p for p in SDK_PATHS), *(Path(p) for p in MAN_PATHS)]:
        sources.append({"kind": "installed-reference", "path": str(path),
                        **digest(path.read_bytes())})
    result = {
        "recordedAt": datetime.now(timezone.utc).isoformat(),
        "classification": "SOURCE_AUDIT_ONLY",
        "host": {"os": command("sw_vers", "-productVersion"),
                 "build": command("sw_vers", "-buildVersion"),
                 "kernel": platform.release(), "arch": platform.machine(),
                 "sdk": command("xcrun", "--show-sdk-version")},
        "upstreamRevision": REVISION,
        "upstreamMatchesInstalledKernel": "not established",
        "collector": digest(Path(__file__).read_bytes()),
        "sources": sources,
        "workloadProcessesLaunched": 0,
        "runtimeQualification": "NOT_RUN_NO_QUALIFIED_CANDIDATE",
    }
    with args.output.open("x") as output:
        json.dump(result, output, indent=2)
        output.write("\n")
    print(f"Recorded {len(sources)} source hashes in {args.output}")


if __name__ == "__main__":
    main()
