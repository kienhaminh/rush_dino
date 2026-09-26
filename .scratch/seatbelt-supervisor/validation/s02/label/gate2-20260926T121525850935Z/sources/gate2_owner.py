"""Disposable controller and Supervisor stand-ins for kernel-label adoption."""

import json
import subprocess
import sys
import time
from pathlib import Path


def main():
    mode, metadata = sys.argv[1:3]
    spec = json.loads(Path(metadata).read_text())
    directory = Path(spec["directory"])
    if mode == "controller":
        child = subprocess.Popen([sys.executable, __file__, "supervisor", metadata], stdin=subprocess.DEVNULL)
        (directory / "controller.json").write_text(json.dumps({"supervisor_pid": child.pid}))
    elif mode == "supervisor":
        with (directory / "stdout.jsonl").open("w") as out, (directory / "stderr.txt").open("w") as err:
            child = subprocess.Popen(spec["argv"], stdout=out, stderr=err, stdin=subprocess.DEVNULL)
        (directory / "supervisor.json").write_text(json.dumps({"root_pid": child.pid}))
    else:
        return 2
    try:
        child.wait(timeout=30)
    except subprocess.TimeoutExpired:
        pass
    return 0


if __name__ == "__main__":
    sys.exit(main())
