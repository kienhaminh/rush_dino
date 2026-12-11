"""Release failures must leave the tag watched by Railway untouched."""

import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


PUBLISH = Path(__file__).resolve().parents[1] / "publish-server.sh"
DOCKER = """#!/usr/bin/env bash
set -eu
echo "$*" >> "$TEST_DIR/calls"
case "$1" in
  buildx)
    case "$2" in
      build)
        tar -xO -f - payload > "$TEST_DIR/built"
        while [[ $1 != --iidfile ]]; do shift; done
        echo sha256:tested > "$2"
        ;;
      imagetools)
        case "$*" in
          *--raw) echo '{"config":{"digest":"sha256:other"}}' ;;
          *) echo sha256:manifest ;;
        esac
        ;;
    esac ;;
  create) echo test-container ;;
  inspect) echo true ;;
  restart) touch "$TEST_DIR/restarted" ;;
  exec)
    case "$3" in
      curl) echo '{"status":"ok","service":"rushdino"}' ;;
      stat)
        if [[ $FAILURE == storage && -f $TEST_DIR/restarted ]]; then echo 2; else echo 1; fi ;;
    esac ;;
esac
"""


class PublishServer(unittest.TestCase):
    def run_until_failure(self, failure):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            origin, checkout = root / "origin", root / "checkout"

            def git(*args):
                subprocess.run(["git", *args], check=True, capture_output=True)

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
            docker = root / "docker"
            docker.write_text(DOCKER)
            docker.chmod(0o755)
            env = dict(os.environ, PATH=f"{root}:{os.environ['PATH']}", TEST_DIR=directory,
                       FAILURE=failure)
            result = subprocess.run([script], env=env, capture_output=True, text=True, timeout=120)
            self.assertNotEqual(result.returncode, 0)
            self.assertEqual((root / "built").read_text(), "new release")
            self.assertEqual((checkout / "payload").read_text(), "uncommitted")
            calls = (root / "calls").read_text()
            self.assertIn("rm -fv test-container", calls)
            self.assertNotIn("imagetools create", calls)
            return calls, result.stderr

    def test_replaced_database_stops_before_push(self):
        calls, error = self.run_until_failure("storage")
        self.assertIn("SQLite file was replaced", error)
        self.assertNotIn("push ", calls)

    def test_registry_image_mismatch_stops_before_latest(self):
        calls, error = self.run_until_failure("registry")
        self.assertIn("push haminhkien98/dinobot:git-", calls)
        self.assertIn("Docker Hub image differs", error)
