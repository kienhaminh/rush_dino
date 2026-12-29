//! Pluggable local tools executed on the operator's machine.

// Keep each wire property next to its Rust field. Requiredness belongs to the
// advertised schema: Serde may accept omissions for compatibility or better errors.
macro_rules! local_args {
    (
        $(#[$attr:meta])* $vis:vis struct $name:ident {
            required { $($(#[$ra:meta])* $rv:vis $r:ident: $rt:ty => $rs:tt,)+ }
            optional { $($(#[$oa:meta])* $ov:vis $o:ident: $ot:ty => $os:tt,)* }
            $(schema_last: $last:ident,)?
        }
    ) => {
        $(#[$attr])*
        $vis struct $name {
            $($(#[$ra])* $rv $r: $rt,)+
            $($(#[$oa])* $ov $o: $ot,)*
        }

        impl $name {
            fn parameters() -> serde_json::Value {
                let fields = [
                    $((stringify!($r), serde_json::json!($rs)),)+
                    $((stringify!($o), serde_json::json!($os)),)*
                ];
                $(
                    let mut fields = fields;
                    fields.sort_by_key(|(name, _)| *name == stringify!($last));
                )?
                let properties: serde_json::Map<_, _> = fields
                    .into_iter()
                    .map(|(key, value)| (key.to_owned(), value))
                    .collect();
                serde_json::json!({
                    "type": "object",
                    "additionalProperties": false,
                    "required": [$(stringify!($r)),+],
                    "properties": properties,
                })
            }
        }
    };
}

pub mod bash;
pub mod edit;
pub mod glob;
pub mod grep;
pub mod read;
pub mod view_image;
pub mod write;

use std::{
    fs,
    io::Write as _,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
    time::SystemTime,
};

use sha2::{Digest, Sha256};

use crate::{policy::LocalPolicy, registry::LocalToolRegistry};

pub const STALE_REVISION_MSG: &str =
    "Local file changed. Read it again with read and supply the latest expected_revision.";

pub fn register_default_tools(registry: &LocalToolRegistry) {
    registry.register(read::ReadTool);
    registry.register(edit::EditTool);
    registry.register(write::WriteTool);
    registry.register(glob::GlobTool);
    registry.register(grep::GrepTool);
    registry.register(bash::BashTool);
    registry.register(view_image::ViewImageTool);
}

pub(crate) fn snapshot_file(path: &Path, max_read_bytes: u64) -> Result<(String, String), String> {
    static NONCE: LazyLock<uuid::Uuid> = LazyLock::new(uuid::Uuid::new_v4);
    let path = path
        .canonicalize()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let meta = fs::metadata(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    if !meta.is_file() {
        return Err(format!("{} is not a regular file", path.display()));
    }
    if meta.len() > max_read_bytes {
        return Err(format!(
            "{} exceeds {} byte read limit ({} bytes)",
            path.display(),
            max_read_bytes,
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
    if let Ok(time) = meta.modified() {
        if let Ok(modified) = time.duration_since(SystemTime::UNIX_EPOCH) {
            hash.update(modified.as_nanos().to_le_bytes());
        }
    }
    hash.update(text.as_bytes());
    Ok((text, hex::encode(hash.finalize())))
}

pub(crate) fn save_checked(
    path: &Path,
    content: &str,
    expected: Option<&str>,
    max_read_bytes: u64,
) -> Result<(), String> {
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
            return Err("Local file is read-only".into());
        }
        #[cfg(unix)]
        let permissions = {
            use std::os::unix::fs::PermissionsExt;
            fs::Permissions::from_mode(permissions.mode() & 0o777)
        };
        if snapshot_file(&target, max_read_bytes)?.1 != expected {
            return Err(STALE_REVISION_MSG.to_owned());
        }
        staged
            .as_file()
            .set_permissions(permissions)
            .map_err(|e| e.to_string())?;
        staged.persist(&target).map_err(|e| e.to_string())?;
    } else {
        staged.persist_noclobber(path).map_err(|e| {
            if e.error.kind() == std::io::ErrorKind::AlreadyExists {
                "Local file already exists. Read it first with read and supply expected_revision."
                    .to_owned()
            } else {
                e.to_string()
            }
        })?;
    }
    Ok(())
}

pub(crate) fn resolve_search_root(policy: &LocalPolicy, raw_path: &str) -> Result<PathBuf, String> {
    let root = policy.expand_path(raw_path)?;
    policy.check_path_allowed(&root)?;
    if !root.exists() {
        return Err(format!("Path not found: {}", root.display()));
    }
    Ok(root)
}
