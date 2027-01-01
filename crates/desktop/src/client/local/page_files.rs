//! What a running page or a frame of a canvas may load: the files of My Space it is made of or
//! reads.
use super::disk;
use crate::client::{ApiClient, ApiError};
use crate::models::{sheet::given, spaces::FileKind};
use std::path::PathBuf;

/// Larger files do not load; the page is told so.
const MAX_ASSET_BYTES: u64 = 16 * 1024 * 1024;

/// The files a page may ask for, by their path from `folder`.
#[derive(Debug, Clone)]
pub struct PageFiles {
    root: PathBuf,
    folder: String,
}

impl PageFiles {
    /// The files in `folder` of `root` and below it; an empty `folder` is all of `root`.
    pub fn new(root: PathBuf, folder: &str) -> Self {
        let folder = folder.to_owned();
        Self { root, folder }
    }

    /// The file's bytes and type. Only what a page is made of, never a file with credentials in
    /// it: a bot can look at the page, and may not read those.
    pub fn read(&self, path: &str) -> Option<(Vec<u8>, &'static str)> {
        let kind = content_type(path)?;
        let full = if self.folder.is_empty() {
            path.to_owned()
        } else {
            format!("{}/{path}", self.folder)
        };
        let file = disk::resolve(&self.root, &full).ok()?;
        let meta = file.symlink_metadata().ok()?;
        if !meta.is_file() || meta.len() > MAX_ASSET_BYTES {
            return None;
        }
        let bytes = std::fs::read(file).ok()?;
        let text = std::str::from_utf8(&bytes).ok();
        if text.is_some_and(disk::contains_secret) {
            return None;
        }
        // A page reads the numbers of a table, not how they are worked out.
        let calculated = match FileKind::from_name(path) {
            FileKind::Table => text.and_then(given::calculated),
            _ => None,
        };
        Some((calculated.map_or(bytes, String::into_bytes), kind))
    }
}

/// The type a page's file is served as; `None` for one a page is not made of.
fn content_type(path: &str) -> Option<&'static str> {
    let (_, extension) = path.rsplit_once('.')?;
    Some(match extension.to_ascii_lowercase().as_str() {
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "csv" => "text/csv; charset=utf-8",
        "tsv" => "text/tab-separated-values; charset=utf-8",
        "md" | "markdown" => "text/markdown; charset=utf-8",
        "txt" => "text/plain; charset=utf-8",
        "svg" => "image/svg+xml; charset=utf-8",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        // Drawings of an Office file (`models/media/office.rs`); WebKit shows both as pictures.
        "pdf" => "application/pdf",
        "tif" | "tiff" => "image/tiff",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "wasm" => "application/wasm",
        _ => return None,
    })
}

impl ApiClient {
    /// What the frames of a canvas may load: all of its Space, where the styles they share lie.
    pub fn canvas_files(&self, id: &str) -> Result<PageFiles, ApiError> {
        Ok(PageFiles::new(self.local_space_root(id)?, ""))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_files_serves_allowed_assets_evaluates_tables_and_blocks_secrets_and_traversal() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        std::fs::create_dir_all(root.join("site/img")).unwrap();
        for (path, text) in [
            ("site/plan.html", "<h1>Plan</h1>"),
            ("site/app.js", "let a = 1"),
            ("site/img/logo.svg", "<svg/>"),
            ("site/notes.md", "# Notes"),
            ("site/setup.sh", "echo hello"),
            ("site/keys.json", "api_key=sk-live-123456789"),
            ("site/sales.csv", "month,total\nJul,12\nAll,=B2*2\n"),
            ("above.css", "body{}"),
        ] {
            std::fs::write(root.join(path), text).unwrap();
        }
        let files = PageFiles::new(root.clone(), "site");
        let (script, kind) = files.read("app.js").unwrap();
        assert_eq!(
            (script.as_slice(), kind),
            (&b"let a = 1"[..], "text/javascript; charset=utf-8")
        );
        assert!(files.read("img/logo.svg").is_some());
        assert_eq!(files.read("notes.md").unwrap().0, b"# Notes");
        let sales = files.read("sales.csv").unwrap().0;
        assert_eq!(sales, b"month,total\nJul,12\nAll,24\n");
        for refused in [
            "setup.sh",
            "keys.json",
            "../above.css",
            "missing.png",
            "/app.js",
        ] {
            assert!(files.read(refused).is_none(), "{refused}");
        }
        let whole = PageFiles::new(root, "");
        assert!(whole.read("above.css").is_some());
        assert!(whole.read("site/notes.md").is_some());
        for refused in ["site/keys.json", "../above.css", "site"] {
            assert!(whole.read(refused).is_none(), "{refused}");
        }
    }
}
