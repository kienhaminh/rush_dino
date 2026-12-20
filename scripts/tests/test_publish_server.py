"""Verify that publishing a dev server image smoke tests it, pushes only its dev tag and deploys nothing."""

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
            revision = subprocess.run(["git", "-C", str(origin), "rev-parse", "HEAD"], check=True,
                                      capture_output=True, text=True).stdout.strip()
            return result, calls, built, payload, revision

    def test_publish_builds_origin_dev_and_pushes_its_dev_tag_without_deploying(self):
        result, calls, built, payload, revision = self.run_release()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(built, "new release")
        self.assertIn("docker rm -fv test-container", calls)
        self.assertIn(f"docker push haminhkien98/dinobot:dev-{revision[:12]}", calls)
        self.assertNotIn("railway ", calls)
        self.assertIsNone(payload)
        self.assertNotIn(":latest", calls)

    def test_no_push_runs_smoke_only(self):
        result, calls, _, _, _ = self.run_release("--no-push")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertNotIn("docker push", calls)
        self.assertNotIn("railway ", calls)
        self.assertNotIn("curl -sS", calls)

    def test_storage_failure_stops_before_registry(self):
        result, calls, _, _, _ = self.run_release(FAILURE="storage")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("SQLite file was replaced", result.stderr)
        self.assertNotIn("docker push", calls)

    def test_registry_error_does_not_push(self):
        result, calls, _, _, _ = self.run_release(TAG_STATUS="500")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("HTTP 500", result.stderr)
        self.assertNotIn("docker push", calls)

    def test_existing_different_image_is_never_overwritten(self):
        result, calls, _, _, _ = self.run_release(TAG_STATUS="200", IMAGE="other")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("differs from the tested image", result.stderr)
        self.assertNotIn("docker push", calls)

    def test_existing_identical_image_is_reported_again(self):
        result, calls, _, _, _ = self.run_release(TAG_STATUS="200")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertNotIn("docker push", calls)
        self.assertIn("Published haminhkien98/dinobot:dev-", result.stdout)

    def test_new_registry_image_mismatch_fails(self):
        result, calls, _, _, _ = self.run_release(IMAGE="other")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("docker push", calls)

    def test_a_version_or_unknown_argument_fails_before_work(self):
        # Numbered tags belong to releases; this script never takes one.
        for args in (("0.1.5",), ("latest",), ("--no-push", "0.1.5")):
            with self.subTest(args=args):
                result, calls, _, _, _ = self.run_release(*args)
                self.assertEqual(result.returncode, 2)
                self.assertEqual(calls, "")


if __name__ == "__main__":
    unittest.main()
