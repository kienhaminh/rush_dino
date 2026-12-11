"""Verify publishing and deployment ordering at the release command boundary."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

PUBLISH = Path(__file__).resolve().parents[1] / "publish-server.sh"
DOCKER = r'''#!/usr/bin/env bash
set -eu
echo "docker $*" >> "$TEST_DIR/calls"
case "$1" in
  buildx)
    case "$2" in
      build)
        tar -xO -f - payload > "$TEST_DIR/built"
        while [[ $1 != --iidfile ]]; do shift; done
        echo sha256:tested > "$2" ;;
      imagetools)
        case "$*" in
          *--raw) echo "{\"config\":{\"digest\":\"sha256:${IMAGE:-tested}\"}}" ;;
          *) echo sha256:manifest ;;
        esac ;;
    esac ;;
  create) echo test-container ;;
  inspect) echo true ;;
  restart) touch "$TEST_DIR/restarted" ;;
  exec)
    case "$3" in
      curl) echo '{"status":"ok","service":"rushdino"}' ;;
      stat)
        if [[ ${FAILURE:-} == storage && -f $TEST_DIR/restarted ]]; then echo 2; else echo 1; fi ;;
    esac ;;
esac
'''
CURL = r'''#!/usr/bin/env bash
set -eu
echo "curl $*" >> "$TEST_DIR/calls"
case "${*: -1}" in
  */tags/*) echo "${TAG_STATUS:-404}" ;;
  *) echo "${REPO_STATUS:-200}" ;;
esac
'''
RAILWAY = r'''#!/usr/bin/env bash
set -eu
echo "railway $*" >> "$TEST_DIR/calls"
cat > "$TEST_DIR/railway-input"
if [[ -n ${RAILWAY_RESULT:-} ]]; then
  echo "$RAILWAY_RESULT"
else
  echo '{"committed":true}'
fi
'''


class PublishServer(unittest.TestCase):
    def run_release(self, *args, **variables):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            origin, checkout = root / "origin", root / "checkout"

            def git(*git_args):
                subprocess.run(["git", *git_args], check=True, capture_output=True)

            git("init", "-b", "dev", str(origin))
            (origin / "payload").write_text("first")
            git("-C", str(origin), "add", "payload")

            def commit():
                git("-C", str(origin), "-c", "user.name=test", "-c", "user.email=test@example.org",
                    "-c", "commit.gpgsign=false", "commit", "-am", "test")

            commit()
            git("clone", str(origin), str(checkout))
            (origin / "payload").write_text("new release")
            commit()
            (checkout / "payload").write_text("uncommitted")
            scripts = checkout / "scripts"
            scripts.mkdir()
            script = scripts / PUBLISH.name
            shutil.copy2(PUBLISH, script)
            for name, content in (("docker", DOCKER), ("curl", CURL), ("railway", RAILWAY)):
                executable = root / name
                executable.write_text(content)
                executable.chmod(0o755)
            env = dict(os.environ, PATH=f"{root}:{os.environ['PATH']}", TEST_DIR=directory, **variables)
            result = subprocess.run([script, *args], env=env, capture_output=True, text=True, timeout=120)
            calls_path = root / "calls"
            calls = calls_path.read_text() if calls_path.exists() else ""
            built = (root / "built").read_text() if (root / "built").exists() else None
            self.assertEqual((checkout / "payload").read_text(), "uncommitted")
            payload = json.loads((root / "railway-input").read_text()) if (root / "railway-input").exists() else None
            return result, calls, built, payload

    def test_release_builds_origin_dev_and_deploys_verified_tag(self):
        result, calls, built, payload = self.run_release("0.1.5")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(built, "new release")
        self.assertIn("docker rm -fv test-container", calls)
        self.assertIn("docker push haminhkien98/dinobot:0.1.5", calls)
        self.assertIn("railway environment edit --project 592c0fc2-49f1-4ba9-ad45-e95158cc3bfd --environment 6122bd12-5e5e-4923-a3c5-9cd8cdf3ab50 --message Deploy server 0.1.5 --json", calls)
        self.assertEqual(payload, {"services": {"8e6be664-391d-4a8f-ba7e-90a49f7c95cc": {"source": {"image": "haminhkien98/dinobot:0.1.5"}}}})
        self.assertLess(calls.index("--raw"), calls.index("railway "))
        self.assertNotIn(":latest", calls)

    def test_no_push_runs_smoke_only(self):
        result, calls, _, _ = self.run_release("--no-push")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertNotIn("docker push", calls)
        self.assertNotIn("railway ", calls)
        self.assertNotIn("curl -sS", calls)

    def test_storage_failure_stops_before_registry(self):
        result, calls, _, _ = self.run_release("0.1.5", FAILURE="storage")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("SQLite file was replaced", result.stderr)
        self.assertNotIn("docker push", calls)
        self.assertNotIn("railway ", calls)

    def test_registry_error_does_not_push_or_deploy(self):
        result, calls, _, _ = self.run_release("0.1.5", TAG_STATUS="500")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("HTTP 500", result.stderr)
        self.assertNotIn("docker push", calls)
        self.assertNotIn("railway ", calls)

    def test_existing_different_image_is_never_overwritten(self):
        result, calls, _, _ = self.run_release("0.1.5", TAG_STATUS="200", IMAGE="other")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("differs from the tested image", result.stderr)
        self.assertNotIn("docker push", calls)
        self.assertNotIn("railway ", calls)

    def test_existing_identical_image_can_retry_deploy(self):
        result, calls, _, _ = self.run_release("0.1.5", TAG_STATUS="200")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertNotIn("docker push", calls)
        self.assertIn("railway environment edit", calls)

    def test_railway_noop_does_not_report_success(self):
        result, calls, _, _ = self.run_release("0.1.5", RAILWAY_RESULT='{"committed": false}')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("did not confirm", result.stderr)
        self.assertIn("railway environment edit", calls)

    def test_new_registry_image_mismatch_does_not_deploy(self):
        result, calls, _, _ = self.run_release("0.1.5", IMAGE="other")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("docker push", calls)
        self.assertNotIn("railway ", calls)

    def test_invalid_versions_fail_before_work(self):
        for version in ("", "latest", "v1.2.3", "1.2", "01.2.3", "1.2.3-rc1"):
            with self.subTest(version=version):
                result, calls, _, _ = self.run_release(version)
                self.assertEqual(result.returncode, 2)
                self.assertEqual(calls, "")


if __name__ == "__main__":
    unittest.main()
