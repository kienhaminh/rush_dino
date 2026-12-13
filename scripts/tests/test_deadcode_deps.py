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


if __name__ == "__main__":
    unittest.main()
