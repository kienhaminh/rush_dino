"""Exercise the operator release command against a disposable Git remote."""

import os
from pathlib import Path
import plistlib
import shutil
import subprocess
import tempfile
import unittest


RELEASE = Path(__file__).resolve().parents[1] / "release.sh"

PUBLISH_GH_SH = r'''#!/bin/sh
first=1
for a in "$@"; do
  if [ "$first" = 1 ]; then
    printf '%s' "$a" >> "$GH_LOG"
    first=0
  else
    printf '\037%s' "$a" >> "$GH_LOG"
  fi
done
printf '\036' >> "$GH_LOG"
scenario="$GH_SCENARIO"
if [ "$1" = "pr" ] && [ "$2" = "view" ]; then
  if [ -f "$GH_COUNT" ]; then
    count=$(($(cat "$GH_COUNT") + 1))
  else
    count=1
  fi
  printf '%s' "$count" > "$GH_COUNT"
  head=$(git rev-parse HEAD)
  base=$(git rev-parse origin/main)
  if [ "$count" -gt 2 ] && [ "$scenario" = "changed_head" ]; then
    head="ffffffffffffffffffffffffffffffffffffffff"
  fi
  if [ "$count" -gt 2 ] && [ "$scenario" = "changed_base" ]; then
    base="eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee"
  fi
  if [ "$count" = 1 ]; then
    checks="[]"
  else
    conclusion="SUCCESS"
    [ "$scenario" = "skipped_qa" ] && conclusion="SKIPPED"
    checks='[{"__typename":"CheckRun","workflowName":"Release","name":"verify","status":"COMPLETED","conclusion":"'"$conclusion"'"}]'
  fi
  if [ -f "$GH_MERGED" ]; then
    state="MERGED"
    merge_commit='{"oid":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}'
  else
    state="OPEN"
    merge_commit="null"
  fi
  printf '{"headRefOid":"%s","baseRefOid":"%s","state":"%s","statusCheckRollup":%s,"mergeCommit":%s}\n' \
    "$head" "$base" "$state" "$checks" "$merge_commit"
elif [ "$1" = "pr" ] && [ "$2" = "checks" ]; then
  [ "$scenario" = "failed_checks" ] && exit 1
  for a in "$@"; do
    if [ "$a" = "--json" ]; then
      bucket="pass"
      [ "$scenario" = "skipped_qa" ] && bucket="skipping"
      printf '[{"name":"verify","workflow":"Release","bucket":"%s"}]\n' "$bucket"
      exit 0
    fi
  done
elif [ "$1" = "pr" ] && [ "$2" = "merge" ]; then
  : > "$GH_MERGED"
fi
'''


class ReleasePullRequest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls._template_tmp = tempfile.TemporaryDirectory()
        cls.addClassCleanup(cls._template_tmp.cleanup)
        base = Path(cls._template_tmp.name)
        git_env = {**os.environ, "GIT_CONFIG_GLOBAL": "/dev/null"}

        def git(*args, cwd):
            return subprocess.check_output(
                ["git", "-c", "commit.gpgsign=false", *args],
                cwd=cwd, env=git_env, text=True,
            ).strip()

        # Publish scenario template (main + dev + v0.1.7 + stubs)
        cls._publish_template = base / "publish"
        cls._publish_template.mkdir()
        pub_repo = cls._publish_template / "repo"
        pub_remote = cls._publish_template / "origin.git"
        pub_bin = cls._publish_template / "bin"
        pub_bin.mkdir()
        git("init", "--quiet", "--bare", "--initial-branch=main", str(pub_remote), cwd=cls._publish_template)
        git("init", "--quiet", "--initial-branch=main", str(pub_repo), cwd=cls._publish_template)
        git("config", "user.email", "release@example.org", cwd=pub_repo)
        git("config", "user.name", "Release Test", cwd=pub_repo)
        git("config", "commit.gpgsign", "false", cwd=pub_repo)
        git("remote", "add", "origin", "../origin.git", cwd=pub_repo)
        (pub_repo / "scripts").mkdir()
        shutil.copy2(RELEASE, pub_repo / "scripts" / "release.sh")
        publish = pub_repo / "scripts" / "local-desktop-release.sh"
        publish.write_text('#!/bin/sh\nprintf "%s\\n" "$@" > "$GH_MERGED-args"\n')
        publish.chmod(0o755)
        (pub_repo / "Cargo.toml").write_text('[workspace.package]\nversion = "0.1.4"\n')
        (pub_repo / "Cargo.lock").write_text("fixture\n")
        git("add", ".", cwd=pub_repo)
        git("commit", "--quiet", "-m", "dev", cwd=pub_repo)
        git("branch", "dev", cwd=pub_repo)
        (pub_repo / "Cargo.toml").write_text('[workspace.package]\nversion = "0.1.5"\n')
        git("commit", "--quiet", "-am", "previous release", cwd=pub_repo)
        git("tag", "v0.1.7", cwd=pub_repo)
        git("push", "--quiet", "origin", "main", "dev", "v0.1.7", cwd=pub_repo)
        git("switch", "--quiet", "dev", cwd=pub_repo)
        (pub_bin / "cargo").write_text("#!/bin/sh\nexit 0\n")
        (pub_bin / "sleep").write_text("#!/bin/sh\nexit 0\n")
        (pub_bin / "gh").write_text(PUBLISH_GH_SH)
        for name in ("cargo", "sleep", "gh"):
            (pub_bin / name).chmod(0o755)

        # Simple template (main with Cargo.toml 0.1.4 + Cargo.lock)
        cls._simple_template = base / "simple"
        cls._simple_template.mkdir()
        simple_repo = cls._simple_template / "repo"
        simple_remote = cls._simple_template / "origin.git"
        simple_bin = cls._simple_template / "bin"
        simple_bin.mkdir()
        git("init", "--quiet", "--bare", "--initial-branch=main", str(simple_remote), cwd=cls._simple_template)
        git("init", "--quiet", "--initial-branch=main", str(simple_repo), cwd=cls._simple_template)
        git("config", "user.email", "release@example.org", cwd=simple_repo)
        git("config", "user.name", "Release Test", cwd=simple_repo)
        git("config", "commit.gpgsign", "false", cwd=simple_repo)
        git("remote", "add", "origin", "../origin.git", cwd=simple_repo)
        (simple_repo / "scripts").mkdir()
        shutil.copy2(RELEASE, simple_repo / "scripts" / "release.sh")
        (simple_repo / "Cargo.toml").write_text('[workspace.package]\nversion = "0.1.4"\n')
        (simple_repo / "Cargo.lock").write_text("fixture\n")
        git("add", ".", cwd=simple_repo)
        git("commit", "--quiet", "-m", "Initialize release fixture", cwd=simple_repo)
        git("push", "--quiet", "origin", "main", cwd=simple_repo)
        (simple_bin / "cargo").write_text("#!/bin/sh\nexit 0\n")
        (simple_bin / "cargo").chmod(0o755)

    def test_publish_waits_for_checks_and_guards_merge(self):
        for scenario in ("success", "changed_head", "failed_checks", "changed_base", "skipped_qa"):
            with self.subTest(scenario=scenario), tempfile.TemporaryDirectory() as directory:
                root = Path(directory) / "work"
                shutil.copytree(self._publish_template, root)
                repo, remote, bin_dir = root / "repo", root / "origin.git", root / "bin"
                env = dict(
                    os.environ,
                    PATH=f"{bin_dir}:{os.environ['PATH']}",
                    GIT_CONFIG_GLOBAL="/dev/null",
                    GH_LOG=str(root / "gh-log"),
                    GH_COUNT=str(root / "gh-count"),
                    GH_MERGED=str(root / "gh-merged"),
                    GH_SCENARIO=scenario,
                )

                def git(*args, cwd=repo):
                    return subprocess.check_output(["git", *args], cwd=cwd, env=env, text=True).strip()

                result = subprocess.run(["./scripts/release.sh", "patch", "--publish"],
                                        cwd=repo, env=env, capture_output=True, text=True, timeout=30)
                calls = [rec.split("\x1f") for rec in (root / "gh-log").read_text().split("\x1e") if rec]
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
            root = Path(directory) / "work"
            shutil.copytree(self._simple_template, root)
            repo, remote, bin_dir = root / "repo", root / "origin.git", root / "bin"
            env = dict(
                os.environ,
                PATH=f"{bin_dir}:{os.environ['PATH']}",
                GIT_CONFIG_GLOBAL="/dev/null",
                GH_CALL=str(root / "gh-call"),
            )

            def git(*args, cwd=None):
                return subprocess.check_output(["git", *args], cwd=cwd, env=env, text=True).strip()

            original = git("rev-parse", "main", cwd=repo)
            (bin_dir / "gh").write_text('#!/bin/sh\nprintf "%s\\n" "$@" > "$GH_CALL"\n')
            (bin_dir / "gh").chmod(0o755)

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
            root = Path(directory) / "work"
            shutil.copytree(self._simple_template, root)
            repo, remote, bin_dir = root / "repo", root / "origin.git", root / "bin"
            env = dict(
                os.environ,
                PATH=f"{bin_dir}:{os.environ['PATH']}",
                GIT_CONFIG_GLOBAL="/dev/null",
                GH_CALL=str(root / "gh-call"),
            )

            def git(*args, cwd=None):
                return subprocess.check_output(["git", *args], cwd=cwd, env=env, text=True).strip()

            shutil.copy2(RELEASE.parent / "changelog.py", repo / "scripts" / "changelog.py")
            original_changelog = (
                "# Changelog\n\n"
                "## Unreleased\n\n"
                "* Desktop: keep sent messages visible while confirming\n\n"
                "## v0.1.4 (2026-12-25)\n\n"
                "* CLI: initial release\n"
            )
            (repo / "CHANGELOG.md").write_text(original_changelog)
            git("add", "CHANGELOG.md", "scripts/changelog.py", cwd=repo)
            git("commit", "--quiet", "-m", "Add changelog fixture", cwd=repo)
            git("push", "--quiet", "origin", "main", cwd=repo)
            (bin_dir / "gh").write_text('#!/bin/sh\nprintf \'%s\\037\' "$@" > "$GH_CALL"\n')
            (bin_dir / "gh").chmod(0o755)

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

            args = (root / "gh-call").read_text().removesuffix("\x1f").split("\x1f")
            body = args[args.index("--body") + 1]
            self.assertIn("## What's Changed", body)
            self.assertIn("* Desktop: keep sent messages visible while confirming", body)


class ReleaseVersionSyncTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls._template_tmp = tempfile.TemporaryDirectory()
        cls.addClassCleanup(cls._template_tmp.cleanup)
        cls._template_repo = Path(cls._template_tmp.name) / "repo"
        (cls._template_repo / "crates" / "desktop" / "src").mkdir(parents=True)
        (cls._template_repo / "crates" / "desktop" / "assets" / "macos").mkdir(parents=True)

        (cls._template_repo / "Cargo.toml").write_text(
            '[workspace]\nmembers = []\nexclude = ["crates/desktop"]\n\n[workspace.package]\nversion = "0.1.3"\n',
            encoding="utf-8",
        )
        (cls._template_repo / "crates" / "desktop" / "Cargo.toml").write_text(
            '[workspace]\n\n[package]\nname = "rushdino-desktop"\nversion = "0.1.3"\nedition = "2024"\n',
            encoding="utf-8",
        )
        (cls._template_repo / "crates" / "desktop" / "src" / "main.rs").write_text(
            "fn main() {}\n", encoding="utf-8"
        )
        plist = cls._template_repo / "crates" / "desktop" / "assets" / "macos" / "Info.plist"
        plist.write_bytes(plistlib.dumps({"CFBundleShortVersionString": "0.1.3"}))
        cls._cargo_env = {**os.environ, "RUSTC_WRAPPER": ""}
        gen = subprocess.run(
            ["cargo", "generate-lockfile", "--offline"],
            cwd=cls._template_repo / "crates" / "desktop",
            env=cls._cargo_env,
            capture_output=True,
            text=True,
            timeout=20,
        )
        assert gen.returncode == 0, gen.stderr + gen.stdout

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.repo = Path(self.tmp.name) / "repo"
        shutil.copytree(self._template_repo, self.repo)

    def test_updates_workspace_and_desktop_versions_together(self):
        script = f"""
set -euo pipefail
source "{RELEASE}"
trap 'cleanup_release_state $?' EXIT
update_workspace_version "{self.repo}/Cargo.toml" "0.2.0"
update_desktop_version "{self.repo}" "0.2.0"
"""
        res = subprocess.run(
            ["bash", "-c", script], env=self._cargo_env, capture_output=True, text=True, timeout=20
        )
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
        res = subprocess.run(
            ["bash", "-c", script], env=self._cargo_env, capture_output=True, text=True, timeout=20
        )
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
