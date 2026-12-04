import hashlib
from pathlib import Path
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "scripts"))

import lint_repo_rules  # noqa: E402


class RepoRulesLintTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name)
        (self.root / "crates/common/migrations").mkdir(parents=True)
        (self.root / "crates/common/migrations_legacy").mkdir(parents=True)
        legacy = self.root / "crates/common/migrations_legacy/20260101000000_init.sql"
        legacy.write_bytes(b"-- init\n")
        h = hashlib.sha256(legacy.read_bytes()).hexdigest()
        self.legacy_hash = hashlib.sha256(
            f"20260101000000_init.sql:{h}".encode()
        ).hexdigest()

    def tearDown(self):
        self.tmp.cleanup()

    def _lint(self):
        return lint_repo_rules.lint_repo(self.root, self.legacy_hash)

    def test_clean_fixture_passes(self):
        self.assertEqual(self._lint(), [])

    def test_rejects_security_depending_on_common(self):
        sec = self.root / "crates/security/Cargo.toml"
        sec.parent.mkdir(parents=True)
        sec.write_text('[package]\nname = "rushdino-security"\n[dependencies]\nrushdino-common = { path = "../common" }\n')
        errors = self._lint()
        self.assertTrue(any("rushdino-common" in e for e in errors), errors)

    def test_rejects_route_with_sqlx_or_cross_route(self):
        route = self.root / "crates/server/src/routes/foo.rs"
        route.parent.mkdir(parents=True)
        route.write_text('pub fn bad() { let _ = sqlx::query("SELECT 1"); crate::routes::bar::x(); }\n')
        errors = self._lint()
        self.assertTrue(any("sqlx::query" in e for e in errors), errors)
        self.assertTrue(any("crate::routes::bar" in e for e in errors), errors)

    def test_rejects_bad_migration_name_crlf_and_missing_comment(self):
        mig = self.root / "crates/common/migrations/bad_name.sql"
        mig.write_bytes(b"CREATE TABLE t (id TEXT);\r\n")
        errors = self._lint()
        self.assertTrue(any("YYYYMMDDHHMMSS" in e for e in errors), errors)
        self.assertTrue(any("LF line endings" in e for e in errors), errors)
        self.assertTrue(any("'--' contract comment" in e for e in errors), errors)

    def test_rejects_legacy_migration_tampering(self):
        legacy = self.root / "crates/common/migrations_legacy/20260101000000_init.sql"
        legacy.write_bytes(b"-- tampered\n")
        errors = self._lint()
        self.assertTrue(any("migrations_legacy" in e for e in errors), errors)

    def test_rejects_bare_begin_and_query_macro(self):
        src = self.root / "crates/agent/src/store.rs"
        src.parent.mkdir(parents=True)
        src.write_text('fn f() { sqlx::query!("SELECT 1"); sqlx::query("BEGIN"); }\n')
        errors = self._lint()
        self.assertTrue(any("sqlx::query!" in e for e in errors), errors)
        self.assertTrue(any("BEGIN IMMEDIATE" in e for e in errors), errors)

    def test_rejects_desktop_design_violations(self):
        view = self.root / "crates/desktop/src/views/foo.rs"
        view.parent.mkdir(parents=True)
        view.write_text(
            'fn ui() { div().font_weight(FontWeight::BOLD).bg(rgb(0x112233)).shadow_md(); primary_button("a").label("OK"); primary_button("b"); }\n'
        )
        errors = self._lint()
        self.assertTrue(any("FontWeight::BOLD" in e for e in errors), errors)
        self.assertTrue(any("rgb()/rgba()/hsla()" in e for e in errors), errors)
        self.assertTrue(any(".shadow_*" in e for e in errors), errors)
        self.assertTrue(any("generic button labels" in e for e in errors), errors)
        self.assertTrue(any("primary_button()" in e for e in errors), errors)

    def test_rejects_missing_docs_json_target_and_broken_link(self):
        (self.root / "docs").mkdir()
        (self.root / "docs/docs.json").write_text(
            '{"navigation":{"groups":[{"group":"G","pages":["missing"]}]}}'
        )
        (self.root / "docs/index.md").write_text("See [bad](nope.md).\n")
        errors = self._lint()
        self.assertTrue(any("docs/missing.md" in e for e in errors), errors)
        self.assertTrue(any("broken markdown link" in e for e in errors), errors)


if __name__ == "__main__":
    unittest.main()
