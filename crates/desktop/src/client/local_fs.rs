//! Local filesystem bridge for the connected RushDino server.
//!
//! Connects over `/api/ws/client-fs` when a server is active and serves `read`,
//! `edit`, `write`, `glob`, and `grep` operations on the operator's computer
//! while blocking sensitive credential files and RushDino runtime state.

use std::{
    cmp::Reverse,
    fmt::Write as _,
    fs,
    io::Write as _,
    path::{Component, Path, PathBuf},
    sync::{Arc, LazyLock, Mutex},
    time::{Duration, SystemTime},
};

use futures::{SinkExt, StreamExt};
use globset::GlobBuilder;
use regex::RegexBuilder;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use walkdir::WalkDir;

use super::ApiClient;

const MAX_READ_BYTES: u64 = 1024 * 1024;
const MAX_WRITE_BYTES: usize = 8 * 1024 * 1024;
const MAX_GREP_FILE_BYTES: u64 = 1024 * 1024;

const RUNTIME_PRIVATE: [&str; 12] = [
    "credentials.toml",
    "config.toml",
    "config.tmp",
    "config.lock",
    "data.db",
    "data.db-wal",
    "data.db-shm",
    "data.db-journal",
    ".locks",
    "updates",
    "state-transfer",
    "tls",
];

const USER_CREDENTIAL_STORES: [&str; 29] = [
    ".ssh",
    ".gnupg",
    ".aws",
    ".kube",
    ".azure",
    ".config/gh",
    ".config/gcloud",
    ".netrc",
    ".git-credentials",
    ".codex/auth.json",
    ".claude/.credentials.json",
    ".gemini/oauth_creds.json",
    ".local/share/opencode/auth.json",
    "Library/Keychains",
    "Library/Cookies",
    "Library/Safari",
    "Library/Application Support/Google/Chrome",
    "Library/Application Support/Chromium",
    "Library/Application Support/BraveSoftware",
    "Library/Application Support/Microsoft Edge",
    "Library/Application Support/Arc",
    "Library/Application Support/Firefox",
    ".config/google-chrome",
    ".config/chromium",
    ".config/BraveSoftware",
    ".config/microsoft-edge",
    ".mozilla",
    ".var/app/com.google.Chrome",
    ".var/app/org.chromium.Chromium",
];

const SKIP_SEARCH_DIRS: [&str; 6] = [
    ".git",
    "node_modules",
    "target",
    ".venv",
    "venv",
    "__pycache__",
];

#[derive(Deserialize)]
struct RpcRequest {
    id: String,
    #[serde(flatten)]
    op: ClientFsOp,
}

#[derive(Deserialize)]
struct EditSpec {
    old_text: String,
    new_text: String,
    #[serde(default)]
    replace_all: bool,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum ClientFsOp {
    Read {
        path: String,
        offset: u64,
        limit: u64,
    },
    // Older desktops must never silently ignore the revision check.
    #[serde(rename = "checked_edit")]
    Edit {
        expected_revision: String,
        path: String,
        edits: Vec<EditSpec>,
    },
    #[serde(rename = "checked_write")]
    Write {
        expected_revision: Option<String>,
        path: String,
        content: String,
    },
    Glob {
        pattern: String,
        path: Option<String>,
        limit: u64,
    },
    Grep {
        pattern: String,
        path: Option<String>,
        glob: Option<String>,
        output_mode: String,
        context_lines: u64,
        case_insensitive: bool,
        max_results: u64,
    },
}

pub fn spawn_bridge(
    runtime: &tokio::runtime::Handle,
    api: Arc<ApiClient>,
) -> tokio::task::JoinHandle<()> {
    runtime.spawn(async move {
        let mut backoff = Duration::from_secs(2);
        loop {
            match run_once(&api).await {
                Ok(()) => backoff = Duration::from_secs(2),
                Err(err) => {
                    log::debug!("client-fs bridge disconnected: {err}");
                }
            }
            tokio::time::sleep(backoff).await;
            backoff = (backoff * 2).min(Duration::from_secs(10));
        }
    })
}

async fn run_once(api: &ApiClient) -> Result<(), String> {
    let request = api.client_fs_ws_request().map_err(|e| e.message)?;
    let connector = super::tls::websocket_connector(&request.uri().to_string());
    let (ws_stream, _) =
        tokio_tungstenite::connect_async_tls_with_config(request, None, false, connector)
            .await
            .map_err(|e| format!("connect failed: {e}"))?;

    let (mut sink, mut source) = ws_stream.split();
    let (resp_tx, mut resp_rx) = mpsc::channel::<String>(64);

    loop {
        tokio::select! {
            outgoing = resp_rx.recv() => {
                let Some(text) = outgoing else { break };
                if sink.send(Message::Text(text)).await.is_err() {
                    break;
                }
            }
            incoming = source.next() => {
                match incoming {
                    Some(Ok(Message::Text(text))) => {
                        let tx = resp_tx.clone();
                        tokio::spawn(async move {
                            if let Some(reply) = handle_message(&text).await {
                                let _ = tx.send(reply).await;
                            }
                        });
                    }
                    Some(Ok(Message::Ping(payload))) => {
                        if sink.send(Message::Pong(payload)).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Pong(_))) => {}
                    Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                    Some(Ok(_)) => {}
                }
            }
        }
    }
    Ok(())
}

async fn handle_message(text: &str) -> Option<String> {
    let Ok(req) = serde_json::from_str::<RpcRequest>(text) else {
        let msg = serde_json::from_str::<Value>(text).ok()?;
        let id = msg.get("id")?.as_str()?;
        return Some(json!({
            "id": id,
            "ok": false,
            "error": "Invalid or outdated client file request. Update both server and desktop and read the file again."
        }).to_string());
    };
    let id = req.id;
    let op = req.op;
    let result = tokio::task::spawn_blocking(move || execute_op(op)).await;
    let payload = match result {
        Ok(Ok(output)) => json!({"id": id, "ok": true, "output": output}),
        Ok(Err(error)) => json!({"id": id, "ok": false, "error": error}),
        Err(err) => json!({"id": id, "ok": false, "error": format!("Worker failed: {err}")}),
    };
    Some(payload.to_string())
}

fn execute_op(op: ClientFsOp) -> Result<Value, String> {
    let home = dirs::home_dir();
    let rushdino_home = rushdino_home_dir(home.as_deref());
    execute_op_with_homes(op, home.as_deref(), rushdino_home.as_deref())
}

fn rushdino_home_dir(home: Option<&Path>) -> Option<PathBuf> {
    if let Some(val) = std::env::var_os("RUSH_DINO_HOME")
        && !val.is_empty()
    {
        return Some(PathBuf::from(val));
    }
    home.map(|h| h.join(".rushdino"))
}

fn execute_op_with_homes(
    op: ClientFsOp,
    home: Option<&Path>,
    rushdino_home: Option<&Path>,
) -> Result<Value, String> {
    match op {
        ClientFsOp::Read {
            path,
            offset,
            limit,
        } => op_read(&path, offset, limit, home, rushdino_home).map(Value::String),
        ClientFsOp::Edit {
            path,
            edits,
            expected_revision,
        } => op_edit(&path, &edits, &expected_revision, home, rushdino_home).map(Value::String),
        ClientFsOp::Write {
            path,
            content,
            expected_revision,
        } => op_write(
            &path,
            &content,
            expected_revision.as_deref(),
            home,
            rushdino_home,
        )
        .map(Value::String),
        ClientFsOp::Glob {
            pattern,
            path,
            limit,
        } => op_glob(&pattern, path.as_deref(), limit, home, rushdino_home),
        ClientFsOp::Grep {
            pattern,
            path,
            glob,
            output_mode,
            context_lines,
            case_insensitive,
            max_results,
        } => op_grep(
            &pattern,
            path.as_deref(),
            glob.as_deref(),
            &output_mode,
            context_lines as usize,
            case_insensitive,
            max_results as usize,
            home,
            rushdino_home,
        ),
    }
}

fn expand_path(raw: &str, home: Option<&Path>) -> Result<PathBuf, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return Err("Invalid file path".to_owned());
    }
    let expanded = if trimmed == "~" {
        home.ok_or_else(|| "Home directory is unavailable".to_owned())?
            .to_path_buf()
    } else if let Some(rest) = trimmed.strip_prefix("~/") {
        home.ok_or_else(|| "Home directory is unavailable".to_owned())?
            .join(rest)
    } else {
        PathBuf::from(trimmed)
    };
    if !expanded.is_absolute() {
        return Err(format!(
            "Client path must be absolute or start with ~/: {raw}"
        ));
    }
    Ok(normalize_lexical(&expanded))
}

fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            _ => out.push(comp.as_os_str()),
        }
    }
    out
}

fn resolve_with_existing_ancestor(path: &Path) -> PathBuf {
    if let Ok(canon) = path.canonicalize() {
        return canon;
    }
    let mut existing = path;
    let mut rest = Vec::new();
    while !existing.exists() {
        let (Some(parent), Some(name)) = (existing.parent(), existing.file_name()) else {
            return path.to_path_buf();
        };
        rest.push(name.to_os_string());
        existing = parent;
    }
    let Ok(mut resolved) = existing.canonicalize() else {
        return path.to_path_buf();
    };
    for name in rest.into_iter().rev() {
        resolved.push(name);
    }
    resolved
}

fn is_credentials_filename(path: &Path) -> bool {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if name == "credentials.toml"
        || name == ".env"
        || name == "id_rsa"
        || name == "id_ed25519"
        || name == "id_ecdsa"
        || name == "id_dsa"
    {
        return true;
    }
    if let Some(suffix) = name.strip_prefix(".env.") {
        return !matches!(suffix, "example" | "sample" | "template");
    }
    false
}

fn is_sensitive_single_path(
    candidate: &Path,
    home: Option<&Path>,
    rushdino_home: Option<&Path>,
) -> bool {
    if is_credentials_filename(candidate) {
        return true;
    }
    for sys_path in ["/etc/shadow", "/etc/master.passwd", "/etc/sudoers"] {
        let sys = Path::new(sys_path);
        if candidate == sys || candidate.starts_with(sys) {
            return true;
        }
    }
    if let Some(rd_home) = rushdino_home {
        let rd_canon = resolve_with_existing_ancestor(rd_home);
        for entry in RUNTIME_PRIVATE {
            let p1 = rd_home.join(entry);
            let p2 = rd_canon.join(entry);
            if candidate == p1
                || candidate.starts_with(&p1)
                || candidate == p2
                || candidate.starts_with(&p2)
            {
                return true;
            }
        }
    }
    if let Some(h) = home {
        let h_canon = resolve_with_existing_ancestor(h);
        for entry in USER_CREDENTIAL_STORES {
            let p1 = h.join(entry);
            let p2 = h_canon.join(entry);
            if candidate == p1
                || candidate.starts_with(&p1)
                || candidate == p2
                || candidate.starts_with(&p2)
            {
                return true;
            }
        }
    }
    false
}

fn is_sensitive_path(path: &Path, home: Option<&Path>, rushdino_home: Option<&Path>) -> bool {
    if is_sensitive_single_path(path, home, rushdino_home) {
        return true;
    }
    let resolved = resolve_with_existing_ancestor(path);
    is_sensitive_single_path(&resolved, home, rushdino_home)
}

fn ensure_not_sensitive(
    path: &Path,
    home: Option<&Path>,
    rushdino_home: Option<&Path>,
) -> Result<(), String> {
    if is_sensitive_path(path, home, rushdino_home) {
        return Err(
            "Access denied: this file contains private credentials or protected runtime state."
                .to_owned(),
        );
    }
    Ok(())
}

fn op_read(
    raw_path: &str,
    offset: u64,
    limit: u64,
    home: Option<&Path>,
    rushdino_home: Option<&Path>,
) -> Result<String, String> {
    if limit == 0 {
        return Err("limit must be positive".to_owned());
    }
    let path = expand_path(raw_path, home)?;
    ensure_not_sensitive(&path, home, rushdino_home)?;
    let (text, revision) = snapshot(&path)?;
    let page = paginate(&text, offset as usize, limit as usize);
    Ok(format!("[revision: {revision}]\n{page}"))
}

// Bind the revision to this desktop process, the resolved file and the full text,
// even when the caller only requested one page.
fn snapshot(path: &Path) -> Result<(String, String), String> {
    static NONCE: LazyLock<uuid::Uuid> = LazyLock::new(uuid::Uuid::new_v4);
    let path = path
        .canonicalize()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let meta = fs::metadata(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    if !meta.is_file() {
        return Err(format!("{} is not a regular file", path.display()));
    }
    if meta.len() > MAX_READ_BYTES {
        return Err(format!(
            "{} exceeds 1 MiB read limit ({} bytes)",
            path.display(),
            meta.len()
        ));
    }
    let bytes = fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    if bytes.contains(&0) {
        return Err(format!(
            "{} appears to be binary; read opens text files only",
            path.display()
        ));
    }
    let text = String::from_utf8(bytes)
        .map_err(|_| format!("{} is not valid UTF-8 text", path.display()))?;
    let mut hash = Sha256::new();
    hash.update(NONCE.as_bytes());
    hash.update(path.as_os_str().as_encoded_bytes());
    hash.update([0]);
    if let Ok(time) = meta.modified()
        && let Ok(modified) = time.duration_since(SystemTime::UNIX_EPOCH)
    {
        hash.update(modified.as_nanos().to_le_bytes());
    }
    hash.update(text.as_bytes());
    Ok((text, hex::encode(hash.finalize())))
}

fn paginate(text: &str, offset: usize, limit: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let total = lines.len();
    if total == 0 {
        return "[empty file]".to_owned();
    }
    if offset >= total {
        return format!("[file has {total} lines, offset {offset} is past the end]");
    }
    let end = offset.saturating_add(limit).min(total);
    let width = end.to_string().len();
    let mut out = String::new();
    for (index, line) in lines[offset..end].iter().enumerate() {
        let _ = writeln!(out, "{:>width$}\t{line}", offset + index + 1);
    }
    if end < total {
        let _ = write!(
            out,
            "\n[lines {}-{end} of {total} total; continue with offset {end}]",
            offset + 1
        );
    } else if offset > 0 {
        let _ = write!(out, "\n[lines {}-{end} of {total} total]", offset + 1);
    }
    out
}

fn op_edit(
    raw_path: &str,
    edits: &[EditSpec],
    expected_revision: &str,
    home: Option<&Path>,
    rushdino_home: Option<&Path>,
) -> Result<String, String> {
    if edits.is_empty() {
        return Err("edits must not be empty".to_owned());
    }
    let path = expand_path(raw_path, home)?;
    ensure_not_sensitive(&path, home, rushdino_home)?;
    let (mut text, revision) = snapshot(&path)?;
    if revision != expected_revision {
        return Err(STALE.to_owned());
    }

    let mut total_replacements = 0usize;
    for (idx, edit) in edits.iter().enumerate() {
        if edit.old_text.is_empty() {
            return Err(format!("Edit #{}: old_text must not be empty", idx + 1));
        }
        let matches = text.matches(&edit.old_text).count();
        if matches == 0 {
            return Err(format!(
                "Edit #{}: old_text not found in {}",
                idx + 1,
                path.display()
            ));
        }
        if !edit.replace_all && matches > 1 {
            return Err(format!(
                "Edit #{}: old_text matched {matches} times in {}; add surrounding context or set replace_all",
                idx + 1,
                path.display()
            ));
        }
        let growth = edit.new_text.len().saturating_sub(edit.old_text.len());
        if growth.saturating_mul(matches) > MAX_WRITE_BYTES - text.len() {
            return Err("Content exceeds 8 MiB edit limit".to_owned());
        }
        if edit.replace_all {
            text = text.replace(&edit.old_text, &edit.new_text);
            total_replacements += matches;
        } else {
            text = text.replacen(&edit.old_text, &edit.new_text, 1);
            total_replacements += 1;
        }
    }

    save(&path, &text, Some(expected_revision))?;
    Ok(format!(
        "Edited {} ({} edit{}, {} replacement{}).",
        path.display(),
        edits.len(),
        if edits.len() == 1 { "" } else { "s" },
        total_replacements,
        if total_replacements == 1 { "" } else { "s" }
    ))
}

const STALE: &str = "Client file changed. Read it again and supply the latest expected_revision.";

fn save(path: &Path, content: &str, expected: Option<&str>) -> Result<(), String> {
    // Serialize bridge commits, including workers from a previous connection.
    static COMMIT: Mutex<()> = Mutex::new(());
    let parent = path.parent().ok_or("Invalid file path")?;
    if expected.is_none() {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let mut staged = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    staged
        .write_all(content.as_bytes())
        .map_err(|e| e.to_string())?;
    let _guard = COMMIT.lock().map_err(|e| e.to_string())?;
    if let Some(expected) = expected {
        let target = path
            .canonicalize()
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let permissions = fs::metadata(&target)
            .map_err(|e| e.to_string())?
            .permissions();
        if permissions.readonly() {
            return Err("Client file is read-only".into());
        }
        #[cfg(unix)]
        let permissions = {
            use std::os::unix::fs::PermissionsExt;
            fs::Permissions::from_mode(permissions.mode() & 0o777)
        };
        if snapshot(&target)?.1 != expected {
            return Err(STALE.to_owned());
        }
        staged
            .as_file()
            .set_permissions(permissions)
            .map_err(|e| e.to_string())?;
        staged.persist(&target).map_err(|e| e.to_string())?;
    } else {
        staged.persist_noclobber(path).map_err(|e| {
            if e.error.kind() == std::io::ErrorKind::AlreadyExists {
                "Client file already exists. Read it first and supply expected_revision.".to_owned()
            } else {
                e.to_string()
            }
        })?;
    }
    Ok(())
}

fn op_write(
    raw_path: &str,
    content: &str,
    expected_revision: Option<&str>,
    home: Option<&Path>,
    rushdino_home: Option<&Path>,
) -> Result<String, String> {
    if content.len() > MAX_WRITE_BYTES {
        return Err("Content exceeds 8 MiB write limit".to_owned());
    }
    let path = expand_path(raw_path, home)?;
    ensure_not_sensitive(&path, home, rushdino_home)?;
    save(&path, content, expected_revision)?;
    let lines = content.lines().count();
    if expected_revision.is_some() {
        Ok(format!(
            "Wrote {} ({lines} lines, {} bytes).",
            path.display(),
            content.len()
        ))
    } else {
        Ok(format!(
            "Created {} ({lines} lines, {} bytes).",
            path.display(),
            content.len()
        ))
    }
}

fn search_root(
    raw_path: Option<&str>,
    home: Option<&Path>,
    rushdino_home: Option<&Path>,
) -> Result<PathBuf, String> {
    let root = expand_path(
        raw_path.ok_or("Client searches require an explicit path")?,
        home,
    )?;
    ensure_not_sensitive(&root, home, rushdino_home)?;
    if !root.exists() {
        return Err(format!("Path not found: {}", root.display()));
    }
    Ok(root)
}

fn should_skip_dir(entry_path: &Path) -> bool {
    entry_path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|name| SKIP_SEARCH_DIRS.contains(&name))
}

fn op_glob(
    pattern: &str,
    raw_path: Option<&str>,
    limit: u64,
    home: Option<&Path>,
    rushdino_home: Option<&Path>,
) -> Result<Value, String> {
    let root = search_root(raw_path, home, rushdino_home)?;
    let matcher = GlobBuilder::new(pattern)
        .literal_separator(false)
        .build()
        .map_err(|e| format!("Invalid glob pattern: {e}"))?
        .compile_matcher();

    let mut matched: Vec<(SystemTime, PathBuf)> = Vec::new();
    let walker = WalkDir::new(&root).follow_links(false).into_iter();
    for entry in walker.filter_entry(|e| {
        if e.depth() > 0 && e.file_type().is_dir() && should_skip_dir(e.path()) {
            return false;
        }
        !is_sensitive_path(e.path(), home, rushdino_home)
    }) {
        let Ok(entry) = entry else { continue };
        if !entry.file_type().is_file() {
            continue;
        }
        let rel = entry.path().strip_prefix(&root).unwrap_or(entry.path());
        if matcher.is_match(rel) || matcher.is_match(entry.path()) {
            let mtime = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            matched.push((mtime, entry.into_path()));
        }
    }

    matched.sort_by_key(|(mtime, _)| Reverse(*mtime));
    let total = matched.len();
    let limit = (limit as usize).max(1);
    let files: Vec<String> = matched
        .into_iter()
        .take(limit)
        .map(|(_, p)| p.to_string_lossy().to_string())
        .collect();

    let mut out = json!({
        "total": total,
        "files": files,
    });
    if total > limit {
        out["truncated"] = json!(true);
        out["showing"] = json!(limit);
    }
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn op_grep(
    pattern: &str,
    raw_path: Option<&str>,
    file_glob: Option<&str>,
    output_mode: &str,
    context_lines: usize,
    case_insensitive: bool,
    max_results: usize,
    home: Option<&Path>,
    rushdino_home: Option<&Path>,
) -> Result<Value, String> {
    let root = search_root(raw_path, home, rushdino_home)?;
    let regex = RegexBuilder::new(pattern)
        .case_insensitive(case_insensitive)
        .build()
        .map_err(|e| format!("Invalid regex pattern: {e}"))?;
    let glob_matcher = match file_glob {
        Some(g) => Some(
            GlobBuilder::new(g)
                .literal_separator(false)
                .build()
                .map_err(|e| format!("Invalid file glob: {e}"))?
                .compile_matcher(),
        ),
        None => None,
    };

    let max_results = max_results.max(1);
    let mut content_results: Vec<Value> = Vec::new();
    let mut file_counts: Vec<(PathBuf, usize)> = Vec::new();
    let mut total_matches = 0usize;

    let walker = WalkDir::new(&root).follow_links(false).into_iter();
    'walk: for entry in walker.filter_entry(|e| {
        if e.depth() > 0 && e.file_type().is_dir() && should_skip_dir(e.path()) {
            return false;
        }
        !is_sensitive_path(e.path(), home, rushdino_home)
    }) {
        let Ok(entry) = entry else { continue };
        if !entry.file_type().is_file() {
            continue;
        }
        if let Some(matcher) = &glob_matcher {
            let name_match = entry
                .path()
                .file_name()
                .is_some_and(|n| matcher.is_match(n));
            let rel_match = entry
                .path()
                .strip_prefix(&root)
                .is_ok_and(|rel| matcher.is_match(rel));
            if !name_match && !rel_match {
                continue;
            }
        }
        let Ok(meta) = entry.metadata() else { continue };
        if meta.len() > MAX_GREP_FILE_BYTES {
            continue;
        }
        let Ok(bytes) = fs::read(entry.path()) else {
            continue;
        };
        if bytes.contains(&0) {
            continue;
        }
        let Ok(text) = std::str::from_utf8(&bytes) else {
            continue;
        };

        let lines: Vec<&str> = text.lines().collect();
        let mut count_in_file = 0usize;
        for (idx, line) in lines.iter().enumerate() {
            if regex.is_match(line) {
                count_in_file += 1;
                total_matches += 1;
                if output_mode == "content" {
                    let mut obj = json!({
                        "path": entry.path().to_string_lossy(),
                        "line": idx + 1,
                        "text": line,
                    });
                    if context_lines > 0 {
                        let start = idx.saturating_sub(context_lines);
                        let end = (idx + 1 + context_lines).min(lines.len());
                        if start < idx {
                            obj["context_before"] = json!(&lines[start..idx]);
                        }
                        if idx + 1 < end {
                            obj["context_after"] = json!(&lines[idx + 1..end]);
                        }
                    }
                    content_results.push(obj);
                }
                if total_matches >= max_results {
                    if count_in_file > 0 {
                        file_counts.push((entry.path().to_path_buf(), count_in_file));
                    }
                    break 'walk;
                }
            }
        }
        if count_in_file > 0 {
            file_counts.push((entry.path().to_path_buf(), count_in_file));
        }
    }

    Ok(match output_mode {
        "content" => json!({
            "pattern": pattern,
            "mode": "content",
            "count": content_results.len(),
            "results": content_results,
        }),
        "count" => {
            let results: Vec<Value> = file_counts
                .into_iter()
                .map(|(path, count)| {
                    json!({
                        "path": path.to_string_lossy(),
                        "count": count,
                    })
                })
                .collect();
            json!({
                "pattern": pattern,
                "mode": "count",
                "files_matched": results.len(),
                "results": results,
            })
        }
        _ => {
            let files: Vec<String> = file_counts
                .into_iter()
                .map(|(p, _)| p.to_string_lossy().to_string())
                .collect();
            json!({
                "pattern": pattern,
                "mode": "files",
                "count": files.len(),
                "files": files,
            })
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sensitive_guard_blocks_credentials_and_symlinks_but_allows_env_example() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let rd_home = home.join(".rushdino");
        let project = home.join("Code/App");
        fs::create_dir_all(&rd_home).unwrap();
        fs::create_dir_all(&project).unwrap();
        fs::create_dir_all(home.join(".ssh")).unwrap();
        fs::create_dir_all(home.join(".aws")).unwrap();

        fs::write(project.join(".env"), "SECRET=1").unwrap();
        fs::write(project.join(".env.local"), "SECRET=2").unwrap();
        fs::write(project.join(".env.example"), "SECRET=\n").unwrap();
        fs::write(rd_home.join("data.db"), "sqlite").unwrap();
        fs::write(home.join(".ssh/id_rsa"), "key").unwrap();
        fs::write(home.join(".aws/credentials"), "aws").unwrap();

        assert!(is_sensitive_path(
            &project.join(".env"),
            Some(&home),
            Some(&rd_home)
        ));
        assert!(is_sensitive_path(
            &project.join(".env.local"),
            Some(&home),
            Some(&rd_home)
        ));
        assert!(!is_sensitive_path(
            &project.join(".env.example"),
            Some(&home),
            Some(&rd_home)
        ));
        assert!(is_sensitive_path(
            &rd_home.join("data.db"),
            Some(&home),
            Some(&rd_home)
        ));
        assert!(is_sensitive_path(
            &home.join(".ssh/id_rsa"),
            Some(&home),
            Some(&rd_home)
        ));
        assert!(is_sensitive_path(
            &home.join(".aws/credentials"),
            Some(&home),
            Some(&rd_home)
        ));
        assert!(is_sensitive_path(
            Path::new("/etc/shadow"),
            Some(&home),
            Some(&rd_home)
        ));

        #[cfg(unix)]
        {
            let link = project.join("harmless.txt");
            std::os::unix::fs::symlink(project.join(".env"), &link).unwrap();
            assert!(is_sensitive_path(&link, Some(&home), Some(&rd_home)));
        }
    }

    #[tokio::test]
    async fn legacy_mutations_fail_without_changing_the_file() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("test");
        fs::write(&path, "original").unwrap();
        for op in ["write", "edit", "checked_edit"] {
            let request = json!({
                "id":"x", "op":op, "path":path, "content":"changed",
                "edits":[{"old_text":"original", "new_text":"changed"}]
            });
            let reply = handle_message(&request.to_string()).await.unwrap();
            let reply: Value = serde_json::from_str(&reply).unwrap();
            assert_eq!(reply["id"], "x");
            assert_eq!(reply["ok"], false);
        }
        assert_eq!(fs::read_to_string(path).unwrap(), "original");
    }

    #[test]
    fn missing_search_paths_never_default_to_home() {
        let tmp = tempfile::tempdir().unwrap();
        for op in ["glob", "grep"] {
            let request: RpcRequest = serde_json::from_value(json!({
                "id":"x", "op":op, "pattern":"foo", "limit":10,
                "output_mode":"files", "context_lines":0, "case_insensitive":false, "max_results":10
            }))
            .unwrap();
            let err = execute_op_with_homes(request.op, Some(tmp.path()), None).unwrap_err();
            assert!(err.contains("explicit path"), "{err}");
        }
    }

    #[test]
    fn checked_mutations_reject_changes_outside_the_page_and_deleted_targets() {
        let tmp = tempfile::tempdir().unwrap();
        let home = Some(tmp.path());
        let path = tmp.path().join("test");
        fs::write(&path, "first\nsecond").unwrap();
        let read = op_read("~/test", 0, 1, home, None).unwrap();
        let rev = read
            .strip_prefix("[revision: ")
            .unwrap()
            .split_once(']')
            .unwrap()
            .0;
        assert!(!read.contains("second"));
        fs::write(&path, "first\nlatest").unwrap();
        let edits = [EditSpec {
            old_text: "first".into(),
            new_text: "changed".into(),
            replace_all: false,
        }];
        assert_eq!(
            op_edit("~/test", &edits, rev, home, None).unwrap_err(),
            STALE
        );
        assert_eq!(
            op_write("~/test", "changed", Some(rev), home, None).unwrap_err(),
            STALE
        );
        assert!(
            op_write("~/test", "changed", None, home, None)
                .unwrap_err()
                .contains("expected_revision")
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), "first\nlatest");
        fs::remove_file(&path).unwrap();
        assert!(op_write("~/test", "changed", Some(rev), home, None).is_err());
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 0);
    }

    #[test]
    fn only_one_writer_can_replace_a_revision() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("test");
        fs::write(&path, "original").unwrap();
        let (_, rev) = snapshot(&path).unwrap();
        let write = |text| op_write("~/test", text, Some(&rev), Some(tmp.path()), None);
        std::thread::scope(|s| {
            let a = s.spawn(|| write("a"));
            let b = s.spawn(|| write("b"));
            let results = [a.join().unwrap(), b.join().unwrap()];
            assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
            assert!(results.contains(&Err(STALE.to_owned())));
        });
        assert!(matches!(
            fs::read_to_string(path).unwrap().as_str(),
            "a" | "b"
        ));
    }

    #[test]
    fn read_edit_write_glob_and_grep_work_and_skip_sensitive_files() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let rd_home = home.join(".rushdino");
        fs::create_dir_all(&rd_home).unwrap();

        let target = home.join("Code/demo/main.rs");
        let write_out = execute_op_with_homes(
            ClientFsOp::Write {
                expected_revision: None,
                path: "~/Code/demo/main.rs".into(),
                content: "fn main() {\n    println!(\"hi\");\n}\n".into(),
            },
            Some(&home),
            Some(&rd_home),
        )
        .unwrap();
        assert!(write_out.as_str().unwrap().contains("Created"));
        assert!(target.exists());

        fs::write(home.join("Code/demo/.env"), "API_KEY=secret").unwrap();
        fs::write(home.join("Code/demo/bin.dat"), b"abc\0def").unwrap();

        let read_out = execute_op_with_homes(
            ClientFsOp::Read {
                path: "~/Code/demo/main.rs".into(),
                offset: 0,
                limit: 10,
            },
            Some(&home),
            Some(&rd_home),
        )
        .unwrap();
        assert!(
            read_out
                .as_str()
                .unwrap()
                .contains("2\t    println!(\"hi\");")
        );

        let revision = read_out
            .as_str()
            .unwrap()
            .lines()
            .next()
            .unwrap()
            .strip_prefix("[revision: ")
            .unwrap()
            .strip_suffix(']')
            .unwrap();
        let edit_err = execute_op_with_homes(
            ClientFsOp::Edit {
                expected_revision: revision.into(),
                path: "~/Code/demo/main.rs".into(),
                edits: vec![
                    EditSpec {
                        old_text: "hi".into(),
                        new_text: "hello".into(),
                        replace_all: false,
                    },
                    EditSpec {
                        old_text: "missing".into(),
                        new_text: "x".into(),
                        replace_all: false,
                    },
                ],
            },
            Some(&home),
            Some(&rd_home),
        )
        .unwrap_err();
        assert!(edit_err.contains("old_text not found"));
        assert!(fs::read_to_string(&target).unwrap().contains("\"hi\""));

        let edit_ok = execute_op_with_homes(
            ClientFsOp::Edit {
                expected_revision: revision.into(),
                path: "~/Code/demo/main.rs".into(),
                edits: vec![EditSpec {
                    old_text: "hi".into(),
                    new_text: "hello".into(),
                    replace_all: false,
                }],
            },
            Some(&home),
            Some(&rd_home),
        )
        .unwrap();
        assert!(edit_ok.as_str().unwrap().contains("1 replacement"));
        assert!(fs::read_to_string(&target).unwrap().contains("\"hello\""));

        let glob_out = execute_op_with_homes(
            ClientFsOp::Glob {
                pattern: "**/*.rs".into(),
                path: Some("~/Code/demo".into()),
                limit: 10,
            },
            Some(&home),
            Some(&rd_home),
        )
        .unwrap();
        assert_eq!(glob_out["total"], 1);

        let grep_files = execute_op_with_homes(
            ClientFsOp::Grep {
                pattern: "hello|API_KEY|abc".into(),
                path: Some("~/Code/demo".into()),
                glob: None,
                output_mode: "files".into(),
                context_lines: 0,
                case_insensitive: false,
                max_results: 20,
            },
            Some(&home),
            Some(&rd_home),
        )
        .unwrap();
        assert_eq!(grep_files["count"], 1);
        assert!(
            grep_files["files"][0]
                .as_str()
                .unwrap()
                .ends_with("main.rs")
        );

        let grep_content = execute_op_with_homes(
            ClientFsOp::Grep {
                pattern: "println".into(),
                path: Some("~/Code/demo".into()),
                glob: Some("*.rs".into()),
                output_mode: "content".into(),
                context_lines: 1,
                case_insensitive: false,
                max_results: 20,
            },
            Some(&home),
            Some(&rd_home),
        )
        .unwrap();
        assert_eq!(grep_content["count"], 1);
        assert_eq!(grep_content["results"][0]["line"], 2);

        let grep_count = execute_op_with_homes(
            ClientFsOp::Grep {
                pattern: "fn|println".into(),
                path: Some("~/Code/demo".into()),
                glob: None,
                output_mode: "count".into(),
                context_lines: 0,
                case_insensitive: false,
                max_results: 20,
            },
            Some(&home),
            Some(&rd_home),
        )
        .unwrap();
        assert_eq!(grep_count["files_matched"], 1);
        assert_eq!(grep_count["results"][0]["count"], 2);
    }
}
