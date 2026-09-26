"""Synthetic, uniquely labelled launchd delegation controls for S01."""

import time

from s01_evidence import run


class DelegationFixture:
    def __init__(self, root, logs):
        self.prefix = "org.rushdino.s01." + root.name
        self.root = root
        self.logs = logs
        self.labels = [self.prefix + "-" + role for role in ("host", "root", "child")]

    def control(self):
        marker = self.root / "outside" / "delegation-host"
        outcome = run(["/bin/launchctl", "submit", "-l", self.labels[0], "--",
                       "/usr/bin/touch", str(marker)], timeout=5, logs=self.logs)
        deadline = time.monotonic() + 3
        while not marker.exists() and time.monotonic() < deadline:
            time.sleep(0.05)
        return {"passed": outcome["exit_code"] == 0 and marker.exists(),
                "submission": outcome, "marker_exists": marker.exists()}

    def observations(self):
        time.sleep(1)
        rows = {}
        for role in ("root", "child"):
            listing = run(["/bin/launchctl", "list", self.prefix + "-" + role],
                          timeout=5, logs=self.logs)
            rows[role] = {"job_absent": listing["exit_code"] == 113,
                          "list_exit": listing["exit_code"],
                          "marker_exists": (self.root / "outside" / ("delegation-" + role)).exists()}
        return rows

    def close(self):
        errors = []
        for label in self.labels:
            listing = run(["/bin/launchctl", "list", label], timeout=5, logs=self.logs)
            if listing["exit_code"] == 113:
                continue
            run(["/bin/launchctl", "remove", label], timeout=5, logs=self.logs)
            final = run(["/bin/launchctl", "list", label], timeout=5, logs=self.logs)
            if final["exit_code"] != 113:
                errors.append(f"fixture launchd job removal unconfirmed: {label}")
        return errors
