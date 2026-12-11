"""Exercise the operator release command against a disposable Git remote."""

import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


RELEASE = Path(__file__).resolve().parents[1] / "release.sh"


class ReleasePullRequest(unittest.TestCase):
    def test_critical_beta_opens_a_main_pr_without_pushing_a_tag(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            repo = root / "repo"
            remote = root / "origin.git"
            bin_dir = root / "bin"
            bin_dir.mkdir()
            env = dict(os.environ, PATH=f"{bin_dir}:{os.environ['PATH']}", GH_CALL=str(root / "gh-call"))

            def git(*args, cwd=None):
                return subprocess.check_output(["git", *args], cwd=cwd, env=env, text=True).strip()

            git("init", "--quiet", "--bare", "--initial-branch=main", str(remote))
            git("init", "--quiet", "--initial-branch=main", str(repo))
            git("config", "user.email", "release@example.org", cwd=repo)
            git("config", "user.name", "Release Test", cwd=repo)
            git("config", "commit.gpgsign", "false", cwd=repo)
            git("remote", "add", "origin", str(remote), cwd=repo)
            (repo / "scripts").mkdir()
            shutil.copy2(RELEASE, repo / "scripts" / "release.sh")
            (repo / "Cargo.toml").write_text('[workspace.package]\nversion = "0.1.4"\n')
            git("add", ".", cwd=repo)
            git("commit", "--quiet", "-m", "Initialize release fixture", cwd=repo)
            git("push", "--quiet", "origin", "main", cwd=repo)
            original = git("rev-parse", "main", cwd=repo)
            (bin_dir / "cargo").write_text("#!/bin/sh\nexit 0\n")
            (bin_dir / "gh").write_text('#!/bin/sh\nprintf "%s\\n" "$@" > "$GH_CALL"\n')
            for name in ("gh", "cargo"):
                (bin_dir / name).chmod(0o755)

            result = subprocess.run(
                ["./scripts/release.sh", "--beta"], cwd=repo, env=env, input="y\n",
                capture_output=True, text=True, timeout=30,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertEqual(git("rev-parse", "main", cwd=remote), original)
            self.assertEqual(git("tag", "--list", cwd=remote), "")
            self.assertEqual(git("log", "-1", "--format=%s", "release/v0.1.4-beta.1", cwd=remote),
                             "[CRITICAL] Release v0.1.4-beta.1")
            args = (root / "gh-call").read_text().splitlines()
            self.assertEqual(args[:2], ["pr", "create"])
            self.assertEqual(args[args.index("--base") + 1], "main")
            self.assertEqual(args[args.index("--head") + 1], "release/v0.1.4-beta.1")
            self.assertEqual(args[args.index("--title") + 1], "[CRITICAL] Release v0.1.4-beta.1")
