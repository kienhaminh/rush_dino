//! Owner-selected local Space storage. All disk operations enforce containment, reject links,
//! and dispatch to platform-specific implementations (`unix` / `windows`).
use std::fs;
use std::path::Path;
use std::sync::Mutex;

use crate::models::spaces::{FileKind, NewFileKind, TreeEntry};
use chrono::{DateTime, SecondsFormat, Utc};

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub(super) use unix::{
    canvas, create_bytes, create_folder, dir_identity, identity, import, inspect, inspect_created,
    publish_render, read, read_for_bot, rename, resolve, scan, stage_render_source, trash, write,
};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub(super) use windows::{
    canvas, create_bytes, create_folder, dir_identity, identity, import, inspect, inspect_created,
    publish_render, read, read_for_bot, rename, resolve, scan, stage_render_source, trash, write,
};

pub(super) const MAX_BYTES: u64 = 1024 * 1024;
pub(super) static IO: Mutex<()> = Mutex::new(());

pub(super) fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

pub(super) fn visible(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    !s.is_empty()
        && !s.starts_with('.')
        && !matches!(
            lower.as_str(),
            "node_modules"
                | "vendor"
                | "target"
                | "__pycache__"
                | "cache"
                | "caches"
                | "credentials"
                | "credentials.json"
                | "secrets"
                | "secret"
                | "password"
                | "passwords"
                | "secrets.json"
                | "id_rsa"
                | "id_ed25519"
        )
        && ![
            "credentials.",
            "secrets.",
            "secret.",
            "password.",
            "passwords.",
        ]
        .iter()
        .any(|prefix| lower.starts_with(prefix))
        && !lower.ends_with(".pem")
        && !lower.ends_with(".key")
        && !lower.ends_with(".p12")
        && !lower.ends_with(".pfx")
}

pub(super) fn parts(path: &str) -> Result<Vec<&str>, String> {
    if path == "@local" {
        return Ok(vec![]);
    }
    let rest = path
        .strip_prefix("@local/")
        .ok_or("Expected a local path")?;
    let parts: Vec<_> = rest.split('/').collect();
    if parts.iter().any(|p| {
        *p == "."
            || *p == ".."
            || !visible(p)
            || p.contains('\\')
            || p.contains('\0')
            || (cfg!(windows) && p.contains(':'))
    }) {
        return Err("Invalid or private local path".into());
    }
    Ok(parts)
}

pub(super) fn revision(m: &fs::Metadata) -> String {
    DateTime::<Utc>::from(m.modified().unwrap_or(std::time::UNIX_EPOCH))
        .to_rfc3339_opts(SecondsFormat::Nanos, true)
}

pub(super) fn kind(path: &str, m: &fs::Metadata) -> FileKind {
    if m.is_dir() {
        if path.to_ascii_lowercase().ends_with(".canvas") {
            FileKind::Canvas
        } else {
            FileKind::Folder
        }
    } else {
        FileKind::from_name(path)
    }
}

pub(super) fn contains_secret(content: &str) -> bool {
    content.lines().any(|line| {
        let lower = line.to_ascii_lowercase();
        if lower.contains("-----begin ") && lower.contains("private key-----") {
            return true;
        }
        if lower.contains("bearer ") {
            return true;
        }
        let Some((key, value)) = lower.split_once(['=', ':']) else {
            return false;
        };
        let key = key.trim().trim_matches(['"', '\'']);
        let value = value.trim().trim_matches(['"', '\'', ',', ';']);
        !value.is_empty()
            && (key.contains("api_key")
                || key.contains("api-key")
                || key.contains("apikey")
                || key.contains("token")
                || key.contains("secret_key")
                || key.contains("client_secret")
                || key.contains("password"))
    })
}

pub(super) fn create_file(root: &Path, path: &str, k: NewFileKind) -> Result<TreeEntry, String> {
    let leaf = parts(path)?.last().ok_or("Invalid path")?.to_string();
    let title = leaf.rsplit_once('.').map_or(leaf.as_str(), |(s, _)| s);
    match k {
        NewFileKind::Canvas => {
            if !leaf.to_ascii_lowercase().ends_with(".canvas") {
                return Err("Canvas must end in .canvas".into());
            }
            create_folder(root, path)
        }
        NewFileKind::SvgFrame => create_bytes(
            root,
            path,
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"960\" height=\"640\" viewBox=\"0 0 960 640\">\n</svg>\n",
        ),
        NewFileKind::File => create_bytes(root, path, ""),
        NewFileKind::Doc => create_bytes(root, path, &format!("# {title}\n")),
        NewFileKind::Song => create_bytes(
            root,
            path,
            &format!(
                "{}\n",
                serde_json::to_string_pretty(&serde_json::json!({
                    "format": "rushdino.song",
                    "version": 1,
                    "title": title,
                    "language": "vi",
                    "key": "C major",
                    "meter": "4/4",
                    "tempo": 90,
                    "sections": [],
                    "notes": [],
                    "chords": [],
                    "style": null,
                    "tracks": [{"part": "melody", "instrument": 0, "volume": 1.0, "mute": false, "solo": false}]
                }))
                .map_err(err)?
            ),
        ),
        NewFileKind::Video => create_bytes(
            root,
            path,
            &serde_json::to_string_pretty(&rushdino_video::Project::new(title)).map_err(err)?,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    fn strip_verbatim(path: &Path) -> String {
        let s = path.to_string_lossy();
        s.strip_prefix(r"\\?\").unwrap_or(&s).to_owned()
    }

    fn link_dir(target: &Path, link: &Path) {
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(target, link).unwrap();
        }
        #[cfg(windows)]
        {
            let status = std::process::Command::new("cmd")
                .args([
                    "/C",
                    "mklink",
                    "/J",
                    &strip_verbatim(link),
                    &strip_verbatim(target),
                ])
                .status()
                .unwrap();
            assert!(status.success(), "mklink /J failed");
        }
    }

    fn unlink_dir(link: &Path) {
        #[cfg(unix)]
        {
            fs::remove_file(link).unwrap();
        }
        #[cfg(windows)]
        {
            fs::remove_dir(link).unwrap();
        }
    }

    #[test]
    fn bot_reads_bounded_text_and_rejects_private_and_links() {
        let t = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
        fs::write(t.path().join("ok.txt"), vec![b'a'; 32768]).unwrap();
        assert_eq!(
            read_for_bot(t.path(), "@local/ok.txt").unwrap().len(),
            32768
        );
        fs::write(t.path().join("ok.txt"), vec![b'a'; 32769]).unwrap();
        assert!(read_for_bot(t.path(), "@local/ok.txt").is_err());
        fs::write(t.path().join("ok.txt"), [0xff]).unwrap();
        assert!(read_for_bot(t.path(), "@local/ok.txt").is_err());
        fs::write(t.path().join("ok.txt"), "API_KEY=abc123").unwrap();
        assert!(read_for_bot(t.path(), "@local/ok.txt").is_err());
        fs::write(t.path().join("movie.mp4"), "text").unwrap();
        assert!(read_for_bot(t.path(), "@local/movie.mp4").is_err());
        fs::write(t.path().join("secret.txt"), "private").unwrap();
        assert!(read_for_bot(t.path(), "@local/secret.txt").is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(t.path().join("secret.txt"), t.path().join("link.txt"))
                .unwrap();
            assert!(read_for_bot(t.path(), "@local/link.txt").is_err());
        }
        #[cfg(windows)]
        {
            fs::write(t.path().join("plain.txt"), "hello").unwrap();
            fs::hard_link(t.path().join("plain.txt"), t.path().join("hard.txt")).unwrap();
            assert!(read_for_bot(t.path(), "@local/hard.txt").is_err());
            match std::os::windows::fs::symlink_file(
                t.path().join("secret.txt"),
                t.path().join("link.txt"),
            ) {
                Ok(()) => assert!(read_for_bot(t.path(), "@local/link.txt").is_err()),
                Err(e) if e.raw_os_error() == Some(1314) => {}
                Err(e) => panic!("unexpected symlink error: {e}"),
            }
        }
    }

    #[test]
    fn render_publication_rejects_changed_sources_and_existing_output() {
        let t = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
        let staging = tempfile::tempdir().unwrap();
        let cancel = std::sync::atomic::AtomicBool::new(false);
        fs::write(t.path().join("source.mp4"), "original").unwrap();
        let source = stage_render_source(
            t.path(),
            "@local/source.mp4",
            &staging.path().join("source"),
            None,
            &cancel,
        )
        .unwrap();
        let output = staging.path().join("result");
        fs::write(&output, "result").unwrap();
        fs::write(t.path().join("source.mp4"), "changed").unwrap();
        assert!(
            publish_render(t.path(), "@local/Render.mp4", &output, &[source], &cancel).is_err()
        );
        assert!(!t.path().join("Render.mp4").exists());
        fs::write(t.path().join("Render.mp4"), "keep").unwrap();
        assert!(publish_render(t.path(), "@local/Render.mp4", &output, &[], &cancel).is_err());
        assert_eq!(
            fs::read_to_string(t.path().join("Render.mp4")).unwrap(),
            "keep"
        );
    }

    #[test]
    fn scan_filters_and_canvas_is_atomic() {
        let t = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("passwd"), "secret").unwrap();
        fs::create_dir(t.path().join("Art.canvas")).unwrap();
        fs::write(t.path().join("Art.canvas/Frame.svg"), "<svg/>").unwrap();
        fs::write(t.path().join(".env"), "secret").unwrap();
        fs::write(t.path().join("password.pem"), "secret").unwrap();
        fs::write(t.path().join("credentials.toml"), "secret").unwrap();
        fs::create_dir(t.path().join("docs")).unwrap();
        fs::write(t.path().join("docs/hello.md"), "hello").unwrap();
        link_dir(outside.path(), &t.path().join("link"));
        let found = scan(t.path()).unwrap();
        let paths: Vec<_> = found.iter().map(|x| x["path"].as_str().unwrap()).collect();
        assert_eq!(
            paths,
            ["@local/Art.canvas", "@local/docs", "@local/docs/hello.md"]
        );
        assert!(resolve(t.path(), "@local/link/passwd").is_err());
        assert!(resolve(t.path(), "@local/../etc").is_err());
        assert_eq!(
            canvas(t.path(), "@local/Art.canvas").unwrap().pages[0]
                .frames
                .len(),
            1
        );
        assert_eq!(scan(t.path()).unwrap(), found);
        unlink_dir(&t.path().join("link"));
    }

    #[test]
    fn saves_conflict_and_trash_is_recoverable() {
        let t = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
        create_file(t.path(), "@local/a.md", NewFileKind::Doc).unwrap();
        let revision = read(t.path(), "@local/a.md")
            .unwrap()
            .file
            .modified_at
            .unwrap();
        write(t.path(), "@local/a.md", "new", Some(&revision)).unwrap();
        assert!(write(t.path(), "@local/a.md", "stale", Some(&revision)).is_err());
        assert_eq!(
            read(t.path(), "@local/a.md")
                .unwrap()
                .file
                .content
                .as_deref(),
            Some("new")
        );
        trash(t.path(), "@local/a.md").unwrap();
        assert!(!t.path().join("a.md").exists());
        assert_eq!(
            fs::read_dir(t.path().join(".rushdino-local-trash"))
                .unwrap()
                .count(),
            1
        );
    }

    #[test]
    fn rename_does_not_overwrite() {
        let t = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
        fs::write(t.path().join("a.txt"), "source").unwrap();
        fs::write(t.path().join("b.txt"), "existing").unwrap();
        let id_before = identity(t.path(), "@local/a.txt").unwrap();
        assert!(rename(t.path(), "@local/a.txt", "@local/b.txt").is_err());
        rename(t.path(), "@local/a.txt", "@local/c.txt").unwrap();
        assert_eq!(identity(t.path(), "@local/c.txt").unwrap(), id_before);
        let root_link = t.path().with_extension("link");
        link_dir(t.path(), &root_link);
        assert!(scan(&root_link).is_err());
        unlink_dir(&root_link);
    }

    #[test]
    fn import_collision_and_private_entries() {
        let source = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
        let dest = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
        fs::create_dir(source.path().join("Folder")).unwrap();
        fs::write(source.path().join("Folder/good.txt"), "data").unwrap();
        fs::write(source.path().join("Folder/.env"), "private").unwrap();
        fs::create_dir(dest.path().join("Folder")).unwrap();
        assert_eq!(
            import(dest.path(), "@local", &[source.path().join("Folder")]).unwrap(),
            ["@local/Folder 2"]
        );
        assert!(dest.path().join("Folder 2/good.txt").exists());
        assert!(!dest.path().join("Folder 2/.env").exists());
        assert!(import(dest.path(), "@local", &[dest.path().to_path_buf()]).is_err());
    }
}
