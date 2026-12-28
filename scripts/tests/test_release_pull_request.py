"""Exercise the operator release command against a disposable Git remote."""

import json
import os
from pathlib import Path
import plistlib
import shutil
import subprocess
import tempfile
import unittest


RELEASE = Path(__file__).resolve().parents[1] / "release.sh"


class ReleasePullRequest(unittest.TestCase):
    def test_publish_waits_for_checks_and_guards_merge(self):
        for scenario in ("success", "changed_head", "failed_checks", "changed_base", "skipped_qa"):
            with self.subTest(scenario=scenario), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                repo, remote, bin_dir = root / "repo", root / "origin.git", root / "bin"
                bin_dir.mkdir()
                env = dict(os.environ, PATH=f"{bin_dir}:{os.environ['PATH']}",
                           GH_LOG=str(root / "gh-log"), GH_COUNT=str(root / "gh-count"),
                           GH_MERGED=str(root / "gh-merged"), GH_SCENARIO=scenario)

                def git(*args, cwd=repo):
                    return subprocess.check_output(["git", *args], cwd=cwd, env=env, text=True).strip()

                git("init", "--quiet", "--bare", "--initial-branch=main", str(remote), cwd=root)
                git("init", "--quiet", "--initial-branch=main", str(repo), cwd=root)
                git("config", "user.email", "release@example.org")
                git("config", "user.name", "Release Test")
                git("config", "commit.gpgsign", "false")
                git("remote", "add", "origin", str(remote))
                (repo / "scripts").mkdir()
                shutil.copy2(RELEASE, repo / "scripts" / "release.sh")
                publish = repo / "scripts" / "local-desktop-release.sh"
                publish.write_text('#!/bin/sh\nprintf "%s\\n" "$@" > "$GH_MERGED-args"\n')
                publish.chmod(0o755)
                (repo / "Cargo.toml").write_text('[workspace.package]\nversion = "0.1.4"\n')
                (repo / "Cargo.lock").write_text("fixture\n")
                git("add", ".")
                git("commit", "--quiet", "-m", "dev")
                git("branch", "dev")
                (repo / "Cargo.toml").write_text('[workspace.package]\nversion = "0.1.5"\n')
                git("commit", "--quiet", "-am", "previous release")
                git("tag", "v0.1.7")
                git("push", "--quiet", "origin", "main", "dev", "v0.1.7")
                git("switch", "--quiet", "dev")
                (bin_dir / "cargo").write_text("#!/bin/sh\nexit 0\n")
                (bin_dir / "sleep").write_text("#!/bin/sh\nexit 0\n")
                (bin_dir / "gh").write_text('''#!/usr/bin/env python3
import json, os, pathlib, subprocess, sys
args = sys.argv[1:]
with open(os.environ["GH_LOG"], "a") as f:
    f.write(json.dumps(args) + "\\n")
scenario = os.environ["GH_SCENARIO"]
if args[:2] == ["pr", "view"]:
    count_file = pathlib.Path(os.environ["GH_COUNT"])
    count = int(count_file.read_text()) + 1 if count_file.exists() else 1
    count_file.write_text(str(count))
    head = subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip()
    base = subprocess.check_output(["git", "rev-parse", "origin/main"], text=True).strip()
    if count > 2 and scenario == "changed_head": head = "f" * 40
    if count > 2 and scenario == "changed_base": base = "e" * 40
    checks = [] if count == 1 else [{"__typename": "CheckRun", "workflowName": "Release", "name": "verify", "status": "COMPLETED", "conclusion": "SKIPPED" if scenario == "skipped_qa" else "SUCCESS"}]
    state = "MERGED" if pathlib.Path(os.environ["GH_MERGED"]).exists() else "OPEN"
    print(json.dumps({"headRefOid": head, "baseRefOid": base, "state": state, "statusCheckRollup": checks, "mergeCommit": {"oid": "a"*40} if state == "MERGED" else None}))
elif args[:2] == ["pr", "checks"] and scenario == "failed_checks":
    sys.exit(1)
elif args[:2] == ["pr", "checks"] and "--json" in args:
    print(json.dumps([{"name": "verify", "workflow": "Release", "bucket": "skipping" if scenario == "skipped_qa" else "pass"}]))
elif args[:2] == ["pr", "merge"]:
    pathlib.Path(os.environ["GH_MERGED"]).touch()
''')
                for name in ("cargo", "sleep", "gh"):
                    (bin_dir / name).chmod(0o755)

                result = subprocess.run(["./scripts/release.sh", "patch", "--publish"],
                                        cwd=repo, env=env, capture_output=True, text=True, timeout=30)
                calls = [json.loads(line) for line in (root / "gh-log").read_text().splitlines()]
                merge_calls = [args for args in calls if args[:2] == ["pr", "merge"]]
                self.assertEqual(git("branch", "--show-current"), "dev")
                self.assertEqual(git("tag", "--list", cwd=remote), "v0.1.7")
                self.assertEqual(git("log", "-1", "--format=%s", "release/v0.1.8", cwd=remote), "Release v0.1.8")
                subprocess.run(["git", "merge-base", "--is-ancestor", "origin/main", "origin/release/v0.1.8"],
                               cwd=repo, env=env, check=True)
                if scenario == "success":
                    self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                    self.assertEqual((root / "gh-merged-args").read_text().splitlines(), ["v0.1.8", "a" * 40])
                    self.assertEqual(len(merge_calls), 1)
                    self.assertEqual(merge_calls[0][merge_calls[0].index("--match-head-commit") + 1],
                                     git("rev-parse", "release/v0.1.8", cwd=remote))
                    self.assertEqual(git("branch", "--list", "release/v0.1.8"), "")
                else:
                    self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
                    self.assertEqual(merge_calls, [])
                    self.assertNotEqual(git("branch", "--list", "release/v0.1.8"), "")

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

    def test_release_promotes_changelog_includes_notes_and_rolls_back_on_failure(self):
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
            shutil.copy2(RELEASE.parent / "changelog.py", repo / "scripts" / "changelog.py")
            (repo / "Cargo.toml").write_text('[workspace.package]\nversion = "0.1.4"\n')
            (repo / "Cargo.lock").write_text("fixture\n")
            original_changelog = (
                "# Changelog\n\n"
                "## Unreleased\n\n"
                "* Desktop: keep sent messages visible while confirming\n\n"
                "## v0.1.4 (2026-12-25)\n\n"
                "* CLI: initial release\n"
            )
            (repo / "CHANGELOG.md").write_text(original_changelog)
            git("add", ".", cwd=repo)
            git("commit", "--quiet", "-m", "Initialize changelog fixture", cwd=repo)
            git("push", "--quiet", "origin", "main", cwd=repo)
            (bin_dir / "cargo").write_text("#!/bin/sh\nexit 0\n")
            (bin_dir / "gh").write_text(
                '#!/usr/bin/env python3\nimport json, os, sys\n'
                'with open(os.environ["GH_CALL"], "w") as f: json.dump(sys.argv[1:], f)\n'
            )
            for name in ("gh", "cargo"):
                (bin_dir / name).chmod(0o755)

            # Verify rollback restores CHANGELOG.md when a failure occurs after promotion.
            rollback = subprocess.run(
                [
                    "bash",
                    "-c",
                    f'set -euo pipefail; source "{repo}/scripts/release.sh"; '
                    f"trap 'cleanup_release_state $?' EXIT; "
                    f'backup_version_file "{repo}/CHANGELOG.md"; '
                    f'python3 "{repo}/scripts/changelog.py" promote "{repo}/CHANGELOG.md" "v0.1.5"; '
                    "false",
                ],
                capture_output=True,
                text=True,
                timeout=20,
            )
            self.assertNotEqual(rollback.returncode, 0)
            self.assertEqual((repo / "CHANGELOG.md").read_text(), original_changelog)

            result = subprocess.run(
                ["./scripts/release.sh", "patch"],
                cwd=repo,
                env=env,
                input="n\n",
                capture_output=True,
                text=True,
                timeout=30,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            committed = git("show", "release/v0.1.5:CHANGELOG.md", cwd=remote)
            self.assertIn("## v0.1.5 (", committed)
            self.assertIn("* Desktop: keep sent messages visible while confirming", committed)
            self.assertIn("## Unreleased\n\n## v0.1.5 (", committed)

            args = json.loads((root / "gh-call").read_text())
            body = args[args.index("--body") + 1]
            self.assertIn("## What's Changed", body)
            self.assertIn("* Desktop: keep sent messages visible while confirming", body)


class ReleaseVersionSyncTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.repo = Path(self.tmp.name) / "repo"
        (self.repo / "crates" / "desktop" / "src").mkdir(parents=True)
        (self.repo / "crates" / "desktop" / "assets" / "macos").mkdir(parents=True)

        (self.repo / "Cargo.toml").write_text(
            '[workspace]\nmembers = []\nexclude = ["crates/desktop"]\n\n[workspace.package]\nversion = "0.1.3"\n',
            encoding="utf-8",
        )
        (self.repo / "crates" / "desktop" / "Cargo.toml").write_text(
            '[workspace]\n\n[package]\nname = "rushdino-desktop"\nversion = "0.1.3"\nedition = "2024"\n',
            encoding="utf-8",
        )
        (self.repo / "crates" / "desktop" / "src" / "main.rs").write_text(
            "fn main() {}\n", encoding="utf-8"
        )
        plist = self.repo / "crates" / "desktop" / "assets" / "macos" / "Info.plist"
        plist.write_bytes(plistlib.dumps({"CFBundleShortVersionString": "0.1.3"}))
        gen = subprocess.run(
            ["cargo", "generate-lockfile", "--offline"],
            cwd=self.repo / "crates" / "desktop",
            capture_output=True,
            text=True,
            timeout=20,
        )
        self.assertEqual(gen.returncode, 0, gen.stderr + gen.stdout)

    def tearDown(self):
        self.tmp.cleanup()

    def test_updates_workspace_and_desktop_versions_together(self):
        script = f"""
set -euo pipefail
source "{RELEASE}"
trap 'cleanup_release_state $?' EXIT
update_workspace_version "{self.repo}/Cargo.toml" "0.2.0"
update_desktop_version "{self.repo}" "0.2.0"
"""
        res = subprocess.run(["bash", "-c", script], capture_output=True, text=True, timeout=20)
        self.assertEqual(res.returncode, 0, res.stderr + res.stdout)

        self.assertIn('version = "0.2.0"', (self.repo / "Cargo.toml").read_text(encoding="utf-8"))
        self.assertIn(
            'version = "0.2.0"',
            (self.repo / "crates" / "desktop" / "Cargo.toml").read_text(encoding="utf-8"),
        )
        plist_data = plistlib.loads(
            (self.repo / "crates" / "desktop" / "assets" / "macos" / "Info.plist").read_bytes()
        )
        self.assertEqual(plist_data["CFBundleShortVersionString"], "0.2.0")
        lock_text = (self.repo / "crates" / "desktop" / "Cargo.lock").read_text(encoding="utf-8")
        self.assertIn('name = "rushdino-desktop"\nversion = "0.2.0"', lock_text)

    def test_rolls_back_all_version_files_on_failure(self):
        script = f"""
set -euo pipefail
source "{RELEASE}"
trap 'cleanup_release_state $?' EXIT
update_workspace_version "{self.repo}/Cargo.toml" "0.2.0"
update_desktop_version "{self.repo}" "0.2.0"
false
"""
        res = subprocess.run(["bash", "-c", script], capture_output=True, text=True, timeout=20)
        self.assertNotEqual(res.returncode, 0)

        self.assertIn('version = "0.1.3"', (self.repo / "Cargo.toml").read_text(encoding="utf-8"))
        self.assertIn(
            'version = "0.1.3"',
            (self.repo / "crates" / "desktop" / "Cargo.toml").read_text(encoding="utf-8"),
        )
        plist_data = plistlib.loads(
            (self.repo / "crates" / "desktop" / "assets" / "macos" / "Info.plist").read_bytes()
        )
        self.assertEqual(plist_data["CFBundleShortVersionString"], "0.1.3")
        lock_text = (self.repo / "crates" / "desktop" / "Cargo.lock").read_text(encoding="utf-8")
        self.assertIn('name = "rushdino-desktop"\nversion = "0.1.3"', lock_text)
