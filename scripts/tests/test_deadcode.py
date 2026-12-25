"""Regression tests for workspace isolation in the nightly dead-code report."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import deadcode
sys.path.pop(0)


class WorkspaceScan(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.desktop = self.root / "crates/desktop"
        self.video = self.root / "crates/video/src/lib.rs"
        self.server = self.root / "crates/server/src/lib.rs"
        self.ui = self.desktop / "src/lib.rs"
        for path in (self.video, self.server, self.ui):
            path.parent.mkdir(parents=True)
            path.write_text("pub fn run() {}\n")
        (self.root / "Cargo.toml").write_text('[workspace]\nresolver="2"\nmembers=["crates/server"]\n')
        (self.server.parents[1] / "Cargo.toml").write_text(
            '[package]\nname="server"\nversion="0.1.0"\nedition="2021"\n'
        )
        (self.desktop / "Cargo.toml").write_text(
            '[workspace]\n[package]\nname="desktop"\nversion="0.1.0"\nedition="2021"\n'
        )
        for args in (["init", "-q"], ["add", "crates"]):
            subprocess.run(["git", *args], cwd=self.root, check=True)
        patch = mock.patch.object(deadcode, "ROOT", self.root)
        patch.start()
        self.addCleanup(patch.stop)

    def test_desktop_dep_info_uses_its_own_relative_paths(self):
        for workspace, inputs in [(self.root, "crates/server/src/lib.rs"), (self.desktop, "src/lib.rs")]:
            target = workspace / "target/debug"
            target.mkdir(parents=True)
            (target / "app.d").write_text(f"app: {inputs}\n")
        self.assertEqual(deadcode.orphan_files(), ["crates/video/src/lib.rs"])

    def test_cache_invalidates_only_affected_workspaces_and_shared_dependencies(self):
        # Desktop -> local client -> shared crate. A transitive change affects both indexes.
        client = self.root / "crates/local-client"
        client.mkdir()
        (client / "Cargo.toml").write_text('[dependencies]\nvideo={path="../video"}\n')
        (self.video.parents[1] / "Cargo.toml").write_text('[package]\nname="video"\n')
        with (self.desktop / "Cargo.toml").open("a") as manifest:
            manifest.write('[dependencies]\nlocal-client={path="../local-client"}\n')

        def keys():
            return tuple(deadcode.index_key(w) for w in deadcode.workspaces())

        # Stub tool versions while retaining git's actual view of the fixture.
        with mock.patch.object(deadcode, "subprocess", wraps=subprocess) as runner:
            runner.run.return_value = subprocess.CompletedProcess([], 0, stdout=b"demo")
            a, b = keys()
            self.ui.write_text("pub fn new_ui() {}\n")
            c, d = keys()
            self.assertEqual(a, c)
            self.assertNotEqual(b, d)
            self.server.write_text("pub fn new_api() {}\n")
            e, f = keys()
            self.assertNotEqual(c, e)
            self.assertEqual(d, f)
            self.video.write_text("pub fn shared() {}\n")
            g, h = keys()
            self.assertNotEqual(g, e)
            self.assertNotEqual(h, f)
            (client / "lib.rs").write_text("pub fn connect() {}")
            self.assertNotEqual(deadcode.index_key(self.desktop), h)

    def test_semantic_cache_keeps_cross_workspace_references_and_rechecks_on_change(self):
        def collect(workspace, _index, _tracked, definitions, used):
            if workspace == self.root:
                definitions["video/run"] = ("crates/video/src/lib.rs", 1, "fn", "run")
            else:
                definitions["ui/run"] = ("crates/desktop/src/lib.rs", 1, "fn", "run")
                used.add("video/run")

        def invoke(command, *, cwd, **_kwargs):
            if cwd == self.desktop:
                config = Path(command[command.index("--config-path") + 1])
                self.assertIn("visual-snapshot", json.loads(config.read_text())["cargo"]["features"])
            else:
                self.assertNotIn("--config-path", command)
            Path(command[command.index("--output") + 1]).touch()
            return subprocess.CompletedProcess(command, 0, stderr="")

        files = deadcode.git_files("crates/*.rs")
        with mock.patch.object(deadcode, "git_files", return_value=files), mock.patch.dict(os.environ), \
                mock.patch.object(deadcode, "index_key", return_value="one"), \
                mock.patch.object(deadcode, "collect_symbols", side_effect=collect), \
                mock.patch.object(deadcode, "subprocess", wraps=subprocess) as runner:
            os.environ.pop("RUST_ANALYZER", None)
            runner.run.side_effect = invoke
            expected = ["crates/desktop/src/lib.rs:1 fn run"]
            self.assertEqual(deadcode.semantic_unused_exports(), expected)
            self.assertEqual(deadcode.semantic_unused_exports(), expected)
            self.assertEqual(runner.run.call_count, 2)
            with mock.patch.object(deadcode, "FRESH", True):
                self.assertEqual(deadcode.semantic_unused_exports(), expected)
            self.assertEqual(runner.run.call_count, 4)

    def test_serde_callback_does_not_hide_unrelated_functions(self):
        self.ui.write_text(
            '#[serde(default, deserialize_with = "decode")]\n'
            '// #[serde(default = "unused")]\n'
            'pub fn decode() {}\npub fn unused() {}\n'
        )
        ui = str(self.ui.relative_to(self.root))
        server = str(self.server.relative_to(self.root))
        definitions = {"ui/decode": (ui, 3, "fn", "decode"), "ui/unused": (ui, 4, "fn", "unused"),
                       "server/decode": (server, 1, "fn", "decode")}
        self.assertEqual(deadcode.unused_symbols([ui, server], definitions, set()),
                         [f"{ui}:4 fn unused", f"{server}:1 fn decode"])

    def test_serde_module_alias_only_marks_the_imported_callback(self):
        self.ui.write_text(
            'use crate::format::reader as r;\n'
            '#[serde(default, deserialize_with = "r::decode")]\n'
            '#[serde(serialize_with = "crate::format::reader::encode")]\n'
            '/*\n#[serde(default = "r::unused")]\n*/\n'
        )
        ui = str(self.ui.relative_to(self.root))
        reader = "crates/desktop/src/format/reader.rs"
        definitions = {
            "decode": (reader, 1, "fn", "decode"),
            "encode": (reader, 2, "fn", "encode"),
            "unused": (reader, 3, "fn", "unused"),
            "local": (ui, 7, "fn", "decode"),
        }
        self.assertEqual(deadcode.unused_symbols([ui], definitions, set()),
                         [f"{reader}:3 fn unused", f"{ui}:7 fn decode"])

    def test_conditional_module_paths_include_each_platform_and_default_fallback(self):
        self.ui.write_text(
            '#[cfg_attr(target_os = "macos", path = "mac.rs")]\n'
            '#[cfg_attr(not(target_os = "macos"), path = "elsewhere.rs")]\n'
            'mod native;\n'
            '#[cfg_attr(test, path = "fake.rs")]\n'
            'mod client;\n'
        )
        paths = set(deadcode.declared_modules("crates/desktop/src/lib.rs"))
        for file in ("mac.rs", "elsewhere.rs", "fake.rs", "client.rs"):
            self.assertIn(f"crates/desktop/src/{file}", paths)
        self.assertNotIn("crates/desktop/src/obsolete.rs", paths)

    def test_gated_targets_reach_only_their_declared_modules(self):
        manifest = self.desktop / "Cargo.toml"
        manifest.write_text(
            manifest.read_text()
            + '[features]\nvisual-snapshot=[]\n[[example]]\nname="capture"\npath="examples/capture.rs"\n'
            'required-features=["visual-snapshot"]\n'
            '[[test]]\nname="restart"\npath="tests/restart.rs"\n'
            'required-features=["visual-snapshot"]\n'
            '[[bin]]\nname="fixture"\npath="tests/support/server_main.rs"\n'
            'required-features=["visual-snapshot"]\n'
        )
        for name, body in {
            "examples/capture.rs": '#[path = "capture/design.rs"]\nmod design;\nmod song;',
            "examples/capture/design.rs": "",
            "examples/song.rs": "",
            "tests/restart.rs": '#[path = "support/helper.rs"]\nmod helper;',
            "tests/support/helper.rs": "",
            "tests/support/server_main.rs": "mod dream_control;",
            "tests/support/dream_control.rs": "",
            "tests/platform.rs": "",
            "tests/support/obsolete.rs": "",
        }.items():
            file = self.desktop / name
            file.parent.mkdir(parents=True, exist_ok=True)
            file.write_text(body)
        subprocess.run(["git", "add", "crates"], cwd=self.root, check=True)
        target = self.root / "target"
        target.mkdir()
        (target / "server.d").write_text("server: crates/server/src/lib.rs crates/video/src/lib.rs\n")
        self.assertEqual(deadcode.orphan_files(), ["crates/desktop/tests/support/obsolete.rs"])

    def test_script_references_include_imports_but_not_self_or_comments(self):
        scripts = self.root / "scripts"
        scripts.mkdir()
        (self.root / "README.md").write_text("Run scripts/check.py and scripts/tools")
        (scripts / "check.py").write_text(
            "from report import render\nimport helper as h\nfrom scripts import build\n"
            "# import obsolete\n"
        )
        for name in ("report", "helper", "build", "obsolete"):
            (scripts / f"{name}.py").write_text(f"# {name}.py\n")
        (scripts / "tools").mkdir()
        (scripts / "tools/run.sh").write_text("echo scripts/tools")
        (scripts / "unused").mkdir()
        (scripts / "unused/run.sh").write_text("echo scripts/unused")
        subprocess.run(["git", "add", "README.md", "scripts"], cwd=self.root, check=True)
        self.assertEqual(deadcode.unused_scripts(), ["scripts/obsolete.py", "scripts/unused"])

    def test_new_module_counts_as_a_caller_before_git_add(self):
        self.server.write_text("mod handler;\npub fn dispatched() {}\npub fn abandoned() {}\n")
        self.server.with_name("handler.rs").write_text("pub fn receive() { super::dispatched(); }\n")
        self.assertEqual(deadcode.unused_exports(), ["crates/server/src/lib.rs:3 fn abandoned"])


class CliScanTests(unittest.TestCase):
    def test_scan_handles_uncommitted_deletions_and_still_reports_existing_code(self):
        with tempfile.TemporaryDirectory(prefix="deadcode deletions ") as directory:
            root = Path(directory)
            (root / "scripts").mkdir()
            shutil.copy(Path(__file__).resolve().parents[1] / "deadcode.py", root / "scripts/deadcode.py")
            (root / "Cargo.toml").write_text("[workspace]\nmembers = []\n")
            source = root / "crates/example/src"
            source.mkdir(parents=True)
            (source / "lib.rs").write_text("pub fn genuinely_unused() {}\n")
            removed = source / "removed.rs"
            removed.write_text("pub fn retired() {}\n")
            subprocess.run(["git", "init"], cwd=root, capture_output=True, check=True)
            subprocess.run(["git", "add", "."], cwd=root, check=True)
            removed.unlink()
            dep_info = root / "target/debug/deps/example.d"
            dep_info.parent.mkdir(parents=True)
            dep_info.write_text("example: crates/example/src/lib.rs crates/example/src/removed.rs\n")

            result = subprocess.run([sys.executable, "scripts/deadcode.py"], cwd=root,
                                    capture_output=True, text=True)
            self.assertEqual(result.returncode, 1, result.stderr)
            self.assertIn("crates/example/src/lib.rs:1 fn genuinely_unused", result.stdout)
            self.assertIn("orphan-files: 0", result.stdout)
            self.assertNotIn("removed.rs", result.stdout + result.stderr)
            self.assertNotIn("Traceback", result.stderr)


class DependencyCheckTests(unittest.TestCase):
    @unittest.skipUnless(shutil.which("cargo-machete"), "cargo-machete is not installed")
    def test_renamed_dependencies_and_unused_dependency(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text('''
[package]
name = "fixture"
version = "0.1.0"
edition = "2021"
[dependencies]
webpki = { package = "rustls-webpki", version = "0.103" }
markdown-editor = { package = "gpui-kit-markdown-editor", version = "0.4.1" }
unused-fixture = "1"
''')
            (root / "src" / "lib.rs").write_text("use webpki::EndEntityCert;\nuse markdown_editor::init;\n")
            with mock.patch.object(deadcode, "ROOT", root):
                self.assertEqual(deadcode.unused_deps(), ["fixture: unused-fixture"])

    def test_machete_failure_is_not_a_clean_result(self):
        for code, output in ((2, ""), (0, "error when handling manifest")):
            with self.subTest(code=code), mock.patch.object(deadcode.shutil, "which", return_value="cargo-machete"), \
                    mock.patch.object(deadcode.subprocess, "run", return_value=subprocess.CompletedProcess([], code, output, "failure")):
                with self.assertRaisesRegex(RuntimeError, "cargo machete failed"):
                    deadcode.unused_deps()
