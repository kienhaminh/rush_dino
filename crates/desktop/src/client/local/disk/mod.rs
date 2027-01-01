//! Owner-selected local Space storage. All disk operations enforce containment, reject links,
//! and dispatch to platform-specific implementations (`unix` / `windows`).
use std::fs;
use std::io::Read as _;
use std::path::Path;
use std::sync::Mutex;

use crate::models::spaces::{FileBody, FileContent, FileKind, NewFileKind, TreeEntry, is_office};
use chrono::{DateTime, SecondsFormat, Utc};

mod board;
pub(in crate::client) use board::{change_slides, complete_index, open, place_frames, renamed};

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub(in crate::client) use unix::{
    canvas, copy, create_bytes_identified, create_folder, dir_identity, file, folder_output,
    identity, import, inspect, inspect_created, publish_render, read, read_for_bot, rename,
    resolve, scan, stage_render_source, trash, write, write_force,
};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub(in crate::client) use windows::{
    canvas, copy, create_bytes_identified, create_folder, dir_identity, file, folder_output,
    identity, import, inspect, inspect_created, publish_render, read, read_for_bot, rename,
    resolve, scan, stage_render_source, trash, write, write_force,
};

pub(in crate::client) fn create_bytes(
    root: &Path,
    path: &str,
    bytes: impl AsRef<[u8]>,
) -> Result<TreeEntry, String> {
    create_bytes_identified(root, path, bytes, None).map(|(_, entry)| entry)
}

pub(in crate::client) const MAX_BYTES: u64 = 1024 * 1024;
/// A table of records is longer than a text someone wrote.
const MAX_TABLE_BYTES: u64 = 8 * MAX_BYTES;
/// An Office file has its pictures in it.
const MAX_OFFICE_BYTES: u64 = 64 * MAX_BYTES;
pub(in crate::client) const MAX_SCAN_ENTRIES: usize = 100_000;
pub(in crate::client) const NOT_FOUND_PREFIX: &str = "File not found: ";
pub(in crate::client) static IO: Mutex<()> = Mutex::new(());

/// The most the text file at `path` may hold to be read whole and written.
pub(in crate::client) fn most_bytes(path: &str) -> u64 {
    match FileKind::from_name(path) {
        FileKind::Table => MAX_TABLE_BYTES,
        _ => MAX_BYTES,
    }
}

/// The most the file at `path` may hold to be changed.
fn most_saved(path: &str) -> u64 {
    match is_office(path) {
        true => MAX_OFFICE_BYTES,
        false => most_bytes(path),
    }
}

fn too_large(most: u64) -> String {
    format!("File exceeds {} MiB", most / MAX_BYTES)
}

/// All of the file at `path`, whatever it holds, and its revision.
pub(in crate::client) fn whole(root: &Path, path: &str) -> Result<(Vec<u8>, String), String> {
    let before = inspect(root, path)?;
    let most = most_saved(path);
    if before.1 > most {
        return Err(too_large(most));
    }
    let mut bytes = Vec::new();
    let mut source = file(root, path)?.take(most + 1);
    source.read_to_end(&mut bytes).map_err(err)?;
    if bytes.len() as u64 != before.1 || inspect(root, path)? != before {
        return Err("File changed during read".into());
    }
    Ok((bytes, before.2))
}

/// One extra byte distinguishes a complete file from a truncated preview.
fn read_prefix(file: &mut fs::File, most: u64) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    file.take(most + 1).read_to_end(&mut bytes).map_err(err)?;
    Ok(bytes)
}

fn read_preview(file: &mut fs::File, path: &str, m: &fs::Metadata) -> Result<FileContent, String> {
    let most = most_bytes(path);
    let bytes = read_prefix(file, most)?;
    let (content, truncated) = start_of(bytes, most);
    Ok(FileContent {
        kind: kind(path, m),
        file: FileBody {
            path: path.into(),
            size: m.len(),
            binary: content.is_none(),
            truncated,
            content,
            modified_at: Some(revision(m)),
        },
    })
}

fn check_bot_extension(path: &str) -> Result<(), String> {
    let extension = Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if matches!(
        extension.as_str(),
        "mp4"
            | "mov"
            | "m4v"
            | "webm"
            | "mp3"
            | "wav"
            | "aac"
            | "flac"
            | "ogg"
            | "jpg"
            | "jpeg"
            | "png"
            | "gif"
            | "webp"
            | "pdf"
            | "zip"
            | "gz"
            | "tar"
            | "exe"
            | "dmg"
            | "sqlite"
            | "db"
    ) {
        return Err("Not a text file".into());
    }
    Ok(())
}

fn read_bot_bytes(file: &mut fs::File, path: &str) -> Result<Vec<u8>, String> {
    let most = most_bytes(path);
    let bytes = read_prefix(file, most)?;
    if bytes.len() as u64 > most {
        return Err(too_large(most));
    }
    Ok(bytes)
}

/// Decode only after the platform has verified the file revision.
fn bot_text(bytes: Vec<u8>) -> Result<String, String> {
    if bytes.contains(&0) {
        return Err("Not a UTF-8 text file".into());
    }
    let content = String::from_utf8(bytes).map_err(|_| "Not a UTF-8 text file")?;
    if contains_secret(&content) {
        return Err("File contains private credentials".into());
    }
    Ok(content)
}

/// The text in the first `most` of `bytes`, if they are a text, and whether there are more.
fn start_of(mut bytes: Vec<u8>, most: u64) -> (Option<String>, bool) {
    let truncated = bytes.len() as u64 > most;
    bytes.truncate(most as usize);
    if bytes.contains(&0) {
        return (None, truncated);
    }
    let text = match String::from_utf8(bytes) {
        Ok(text) => Some(text),
        // The cut went through a letter.
        Err(e) if truncated && e.utf8_error().error_len().is_none() => {
            let whole = e.utf8_error().valid_up_to();
            let mut bytes = e.into_bytes();
            bytes.truncate(whole);
            String::from_utf8(bytes).ok()
        }
        Err(_) => None,
    };
    (text, truncated)
}

pub(in crate::client) fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

pub(in crate::client) fn io_err(e: std::io::Error) -> String {
    if e.kind() == std::io::ErrorKind::NotFound {
        format!("{NOT_FOUND_PREFIX}{e}")
    } else {
        e.to_string()
    }
}

pub(in crate::client) fn is_not_found_error(message: &str) -> bool {
    message.starts_with(NOT_FOUND_PREFIX)
        || message.contains("No such file or directory")
        || message.contains("cannot find the file specified")
        || message.contains("cannot find the path specified")
}

pub(in crate::client) fn visible(s: &str) -> bool {
    crate::models::spaces::valid_entry_name(s)
}

pub(in crate::client) fn parts(path: &str) -> Result<Vec<&str>, String> {
    if path.is_empty() {
        return Ok(vec![]);
    }
    if path.starts_with('/') || path.ends_with('/') {
        return Err("Invalid or private local path".into());
    }
    let parts: Vec<_> = path.split('/').collect();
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

pub(in crate::client) fn revision(m: &fs::Metadata) -> String {
    DateTime::<Utc>::from(m.modified().unwrap_or(std::time::UNIX_EPOCH))
        .to_rfc3339_opts(SecondsFormat::Nanos, true)
}

pub(in crate::client) fn kind(path: &str, m: &fs::Metadata) -> FileKind {
    kind_of(path, m.is_dir())
}

/// What a name says of the folder or file that has it.
pub(in crate::client) fn kind_of(path: &str, folder: bool) -> FileKind {
    let named = FileKind::from_name(path);
    match (folder, named.holds_frames()) {
        (true, false) => FileKind::Folder,
        (false, true) => FileKind::Other,
        _ => named,
    }
}

fn is_placeholder_secret(value: &str) -> bool {
    if value.is_empty() {
        return true;
    }
    if value.starts_with('<') && value.ends_with('>') {
        return true;
    }
    if value.starts_with("${") && value.ends_with('}') {
        return true;
    }
    if value.starts_with('$')
        && value.len() > 1
        && value[1..]
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return true;
    }
    if value.chars().all(|c| matches!(c, '*' | 'x' | '.' | '•')) {
        return true;
    }
    matches!(
        value,
        "null"
            | "none"
            | "undefined"
            | "true"
            | "false"
            | "redacted"
            | "example"
            | "placeholder"
            | "changeme"
            | "todo"
    ) || value.starts_with("your_")
        || value.starts_with("your-")
}

fn has_bearer_token(lower: &str) -> bool {
    let mut rest = lower;
    while let Some(idx) = rest.find("bearer ") {
        let valid_boundary = idx == 0
            || !rest[..idx]
                .chars()
                .next_back()
                .is_some_and(char::is_alphanumeric);
        let after = &rest[idx + "bearer ".len()..];
        if valid_boundary {
            let token = after
                .trim_start_matches([' ', '\t'])
                .split_whitespace()
                .next()
                .unwrap_or("")
                .trim_end_matches(['"', '\'', ',', ';', ')', ']', '}']);
            if token.len() >= 16
                && token.chars().all(|c| {
                    c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '+' | '/' | '=')
                })
                && !is_placeholder_secret(token)
            {
                return true;
            }
        }
        rest = after;
    }
    false
}

fn is_secret_key(raw_key: &str) -> bool {
    let key = raw_key.trim().trim_matches(['"', '\'', '`']);
    let key = key.strip_prefix("export ").unwrap_or(key).trim();
    let key = key.strip_prefix("- ").unwrap_or(key).trim();
    let norm = key.replace('-', "_");
    const EXACT_KEYS: &[&str] = &[
        "api_key",
        "apikey",
        "access_token",
        "auth_token",
        "refresh_token",
        "session_token",
        "bearer_token",
        "api_token",
        "bot_token",
        "private_token",
        "secret_token",
        "github_token",
        "slack_token",
        "token",
        "secret_key",
        "client_secret",
        "access_secret",
        "private_key",
        "signing_secret",
        "webhook_secret",
        "password",
        "passwd",
        "pwd",
        "db_password",
    ];
    if EXACT_KEYS.contains(&norm.as_str()) {
        return true;
    }
    const SUFFIXES: &[&str] = &[
        "_api_key",
        "_apikey",
        "_secret_key",
        "_client_secret",
        "_access_token",
        "_auth_token",
        "_refresh_token",
        "_session_token",
        "_bearer_token",
        "_api_token",
        "_bot_token",
        "_private_token",
        "_secret_token",
        "_signing_secret",
        "_webhook_secret",
        "_password",
        "_passwd",
    ];
    SUFFIXES.iter().any(|suffix| norm.ends_with(suffix))
}

pub(in crate::client) fn contains_secret(content: &str) -> bool {
    content.lines().any(|line| {
        let lower = line.to_ascii_lowercase();
        if lower.contains("-----begin ") && lower.contains("private key-----") {
            return true;
        }
        if has_bearer_token(&lower) {
            return true;
        }
        let Some(sep_idx) = lower.find(['=', ':']) else {
            return false;
        };
        let sep = lower.as_bytes()[sep_idx];
        let key = &lower[..sep_idx];
        let value = lower[sep_idx + 1..]
            .trim()
            .trim_matches(['"', '\'', ',', ';']);
        if !is_secret_key(key)
            || value.contains(char::is_whitespace)
            || is_placeholder_secret(value)
        {
            return false;
        }
        // `KEY=value` in env files may carry shorter test/dev keys (e.g. `API_KEY=abc123`),
        // while `key: value` in prose/config requires >= 8 chars to avoid false positives.
        let min_len = if sep == b'=' { 6 } else { 8 };
        if value.len() < min_len {
            return false;
        }
        let key_norm = key.trim().trim_matches(['"', '\'', '`']);
        !(key_norm.contains("token") && value.chars().all(|c| c.is_ascii_digit()))
    })
}

pub(in crate::client) fn create_file(
    root: &Path,
    path: &str,
    k: NewFileKind,
) -> Result<TreeEntry, String> {
    let leaf = parts(path)?.last().ok_or("Invalid path")?.to_string();
    let title = leaf.rsplit_once('.').map_or(leaf.as_str(), |(s, _)| s);
    match k {
        NewFileKind::Canvas => {
            if !leaf.to_ascii_lowercase().ends_with(".canvas") {
                return Err("Canvas must end in .canvas".into());
            }
            create_folder(root, path)
        }
        NewFileKind::Slides => {
            if !leaf.to_ascii_lowercase().ends_with(".slides") {
                return Err("Slides must end in .slides".into());
            }
            create_folder(root, path)
        }
        NewFileKind::SvgFrame => create_bytes(
            root,
            path,
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"960\" height=\"640\" viewBox=\"0 0 960 640\">\n</svg>\n",
        ),
        NewFileKind::File | NewFileKind::Table => create_bytes(root, path, ""),
        NewFileKind::Doc => create_bytes(root, path, format!("# {title}\n")),
        NewFileKind::Song => create_bytes(
            root,
            path,
            format!(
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
        fs::write(t.path().join("ok.txt"), vec![b'a'; MAX_BYTES as usize]).unwrap();
        assert_eq!(
            read_for_bot(t.path(), "ok.txt").unwrap().len() as u64,
            MAX_BYTES
        );
        fs::write(t.path().join("ok.txt"), vec![b'a'; MAX_BYTES as usize + 1]).unwrap();
        assert!(read_for_bot(t.path(), "ok.txt").is_err());
        // A table may be longer, but not without end.
        fs::write(t.path().join("ok.csv"), vec![b'a'; MAX_BYTES as usize + 1]).unwrap();
        assert!(read_for_bot(t.path(), "ok.csv").is_ok());
        let most = MAX_TABLE_BYTES as usize;
        fs::write(t.path().join("ok.csv"), "ế".repeat(most / 3 + 1)).unwrap();
        assert_eq!(
            read_for_bot(t.path(), "ok.csv").unwrap_err(),
            "File exceeds 8 MiB"
        );
        // Its start is shown, up to the last whole letter.
        let start = read(t.path(), "ok.csv").unwrap().file;
        assert!(start.truncated);
        assert_eq!(start.content.unwrap(), "ế".repeat(most / 3));
        for byte in [0, 0xff] {
            fs::write(t.path().join("ok.txt"), [byte]).unwrap();
            assert_eq!(
                read_for_bot(t.path(), "ok.txt").unwrap_err(),
                "Not a UTF-8 text file"
            );
        }
        fs::write(t.path().join("ok.txt"), "API_KEY=abc123").unwrap();
        assert!(read_for_bot(t.path(), "ok.txt").is_err());
        // Reject extensions before checking whether the file exists.
        assert_eq!(
            read_for_bot(t.path(), "missing.Mp4").unwrap_err(),
            "Not a text file"
        );
        fs::write(t.path().join("movie.mp4"), "text").unwrap();
        assert!(read_for_bot(t.path(), "movie.mp4").is_err());
        fs::write(t.path().join("secret.txt"), "private").unwrap();
        assert!(read_for_bot(t.path(), "secret.txt").is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(t.path().join("secret.txt"), t.path().join("link.txt"))
                .unwrap();
            assert!(read_for_bot(t.path(), "link.txt").is_err());
        }
        #[cfg(windows)]
        {
            fs::write(t.path().join("plain.txt"), "hello").unwrap();
            fs::hard_link(t.path().join("plain.txt"), t.path().join("hard.txt")).unwrap();
            assert!(read_for_bot(t.path(), "hard.txt").is_err());
            match std::os::windows::fs::symlink_file(
                t.path().join("secret.txt"),
                t.path().join("link.txt"),
            ) {
                Ok(()) => assert!(read_for_bot(t.path(), "link.txt").is_err()),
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
            "source.mp4",
            &staging.path().join("source"),
            None,
            &cancel,
        )
        .unwrap();
        let output = staging.path().join("result");
        fs::write(&output, "result").unwrap();
        fs::write(t.path().join("source.mp4"), "changed").unwrap();
        assert!(publish_render(t.path(), "Render.mp4", &output, &[source], &cancel).is_err());
        assert!(!t.path().join("Render.mp4").exists());
        fs::write(t.path().join("Render.mp4"), "keep").unwrap();
        assert!(publish_render(t.path(), "Render.mp4", &output, &[], &cancel).is_err());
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
        assert_eq!(paths, ["Art.canvas", "docs", "docs/hello.md"]);
        assert!(resolve(t.path(), "link/passwd").is_err());
        assert!(resolve(t.path(), "../etc").is_err());
        assert_eq!(
            canvas(t.path(), "Art.canvas").unwrap().pages[0]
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
        create_file(t.path(), "a.md", NewFileKind::Doc).unwrap();
        let revision = read(t.path(), "a.md").unwrap().file.modified_at.unwrap();
        write(t.path(), "a.md", "new", Some(&revision)).unwrap();
        assert!(write(t.path(), "a.md", "stale", Some(&revision)).is_err());
        assert_eq!(
            read(t.path(), "a.md").unwrap().file.content.as_deref(),
            Some("new")
        );
        trash(t.path(), "a.md").unwrap();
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
        let id_before = identity(t.path(), "a.txt").unwrap();
        assert!(rename(t.path(), "a.txt", "b.txt").is_err());
        rename(t.path(), "a.txt", "c.txt").unwrap();
        assert_eq!(identity(t.path(), "c.txt").unwrap(), id_before);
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
            import(dest.path(), "", &[source.path().join("Folder")]).unwrap(),
            ["Folder 2"]
        );
        assert!(dest.path().join("Folder 2/good.txt").exists());
        assert!(!dest.path().join("Folder 2/.env").exists());
        assert!(import(dest.path(), "", &[dest.path().to_path_buf()]).is_err());
    }

    #[test]
    fn visible_rejects_whitespace_control_backslash_colon_dots_and_windows_reserved() {
        assert!(visible("notes.md"));
        assert!(visible("console.md"));
        assert!(visible("com10.txt"));
        assert!(!visible(" leading.md"));
        assert!(!visible("trailing.md "));
        assert!(!visible("trailing."));
        assert!(!visible("trailing..."));
        assert!(!visible("bad\nname.md"));
        assert!(!visible("bad\tname.md"));
        assert!(!visible("a/b.md"));
        assert!(!visible("a\\b.md"));
        assert!(!visible("a:b.md"));
        for reserved in [
            "CON",
            "con",
            "con.txt",
            "PRN.md",
            "AUX",
            "nul.tar.gz",
            "COM1",
            "com9.log",
            "LPT1",
            "lpt9.svg",
            "CON .txt",
        ] {
            assert!(!visible(reserved), "should reject {reserved}");
        }
        assert_eq!(
            visible("CON.txt"),
            crate::models::spaces::valid_entry_name("CON.txt")
        );
        assert_eq!(
            visible(".hidden"),
            crate::models::spaces::valid_entry_name(".hidden")
        );
        assert_eq!(
            visible("notes.md"),
            crate::models::spaces::valid_entry_name("notes.md")
        );
    }

    #[test]
    fn regular_canvas_file_is_other_and_canvas_dir_is_canvas() {
        let t = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
        let file = t.path().join("fake.canvas");
        let dir = t.path().join("real.canvas");
        fs::write(&file, "not a bundle").unwrap();
        fs::create_dir(&dir).unwrap();
        assert_eq!(
            kind("fake.canvas", &fs::metadata(&file).unwrap()),
            FileKind::Other
        );
        assert_eq!(
            kind("real.canvas", &fs::metadata(&dir).unwrap()),
            FileKind::Canvas
        );
    }

    #[test]
    fn contains_secret_avoids_ordinary_prose_and_catches_real_secrets() {
        for safe in [
            "max_tokens: 4096",
            "design tokens: primary, secondary",
            "the bearer of good news arrived",
            "API_KEY=<your-key>",
            "OPENAI_API_KEY=your_key_here",
            "password: none",
            "token: 12345678",
        ] {
            assert!(!contains_secret(safe), "should not block: {safe}");
        }
        for secret in [
            "API_KEY=abc123",
            "OPENAI_API_KEY=sk-1234567890abcdef",
            "Authorization: Bearer eyJhbGciOiJIUzI1NiJ9abcdef",
            "password: mysecretpassword",
            "-----BEGIN RSA PRIVATE KEY-----",
        ] {
            assert!(contains_secret(secret), "should block: {secret}");
        }
    }

    #[test]
    fn write_force_overwrites_stale_revision_and_refuses_missing_file() {
        let t = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
        create_file(t.path(), "a.md", NewFileKind::Doc).unwrap();
        let rev = read(t.path(), "a.md").unwrap().file.modified_at.unwrap();
        write(t.path(), "a.md", "v2", Some(&rev)).unwrap();
        assert!(write(t.path(), "a.md", "stale", Some(&rev)).is_err());
        write_force(t.path(), "a.md", "forced").unwrap();
        assert_eq!(
            read(t.path(), "a.md").unwrap().file.content.as_deref(),
            Some("forced")
        );
        let missing_err = write_force(t.path(), "created.md", "hello").unwrap_err();
        assert!(
            is_not_found_error(&missing_err),
            "expected NotFound error, got: {missing_err}"
        );
        assert!(!t.path().join("created.md").exists());
    }

    #[cfg(unix)]
    #[test]
    fn scan_skips_unreadable_non_utf8_symlinks_hardlinks_and_dedups_case() {
        use std::os::unix::ffi::OsStrExt;
        let t = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
        fs::write(t.path().join("Alpha.txt"), "upper").unwrap();
        fs::write(t.path().join("alpha.txt"), "lower").unwrap();
        fs::write(t.path().join("keep.txt"), "ok").unwrap();
        fs::hard_link(t.path().join("keep.txt"), t.path().join("hard.txt")).unwrap();
        std::os::unix::fs::symlink(t.path().join("keep.txt"), t.path().join("sym.txt")).unwrap();
        let bad_utf8 = t.path().join(std::ffi::OsStr::from_bytes(b"bad-\xff.txt"));
        let _ = fs::write(&bad_utf8, "x");
        fs::create_dir(t.path().join("sub")).unwrap();
        fs::write(t.path().join("sub/one.txt"), "1").unwrap();
        std::os::unix::fs::symlink(t.path().join("keep.txt"), t.path().join("sub/link.txt"))
            .unwrap();
        let found = scan(t.path()).unwrap();
        let paths: Vec<_> = found.iter().map(|e| e["path"].as_str().unwrap()).collect();
        // `Alpha.txt` wins over `alpha.txt`; hardlink/symlink entries are excluded;
        // Wait: `keep.txt` has nlink==2 now because of `hard.txt`, so both `keep.txt` and `hard.txt` are excluded!
        assert_eq!(paths, ["Alpha.txt", "sub", "sub/one.txt"]);
        let sub = found.iter().find(|e| e["path"] == "sub").unwrap();
        assert!(sub.get("childCount").is_none());
    }
}
