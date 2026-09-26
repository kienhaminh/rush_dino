#!/usr/bin/python3
import os
import sys
import time
from pathlib import Path


marker = Path(sys.argv[1])
child_pid_file = Path(sys.argv[2])
deadline = time.monotonic() + 15
child = os.fork()
if child == 0:
    os.setsid()
    child_pid_file.write_text(str(os.getpid()))
    while time.monotonic() < deadline:
        with marker.open("ab") as stream:
            stream.write(b"x")
        time.sleep(0.02)
else:
    while time.monotonic() < deadline:
        time.sleep(1)
