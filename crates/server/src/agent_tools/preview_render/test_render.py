import importlib.util
from pathlib import Path
import tempfile
import unittest

spec = importlib.util.spec_from_file_location("preview_render", Path(__file__).with_name("render.py"))
renderer = importlib.util.module_from_spec(spec)
spec.loader.exec_module(renderer)


class AssetBoundaryTests(unittest.TestCase):
    def test_only_visible_local_assets_are_allowed(self):
        with tempfile.TemporaryDirectory() as directory, tempfile.TemporaryDirectory() as outside:
            root = Path(directory).resolve()
            (root / "style.css").write_text("body {}")
            (root / ".secret.css").write_text("secret")
            (root / "document.html").write_text("private")
            (Path(outside) / "secret.css").write_text("secret")
            (root / "link.css").symlink_to(Path(outside) / "secret.css")
            allowed = renderer.asset_path("https://preview.invalid/style.css?v=1", root)
            self.assertEqual(allowed, root / "style.css")
            for url in (
                "https://example.com/style.css", "file:///etc/passwd",
                "https://preview.invalid/.secret.css", "https://preview.invalid/%2e%2e/secret.css",
                "https://preview.invalid/document.html", "https://preview.invalid/link.css",
            ):
                with self.subTest(url=url):
                    self.assertIsNone(renderer.asset_path(url, root))


if __name__ == "__main__":
    unittest.main()
