//! Pluggable local tools executed on the operator's machine.

// Keep each wire property next to its Rust field. Requiredness belongs to the
// advertised schema: Serde may accept omissions for compatibility or better errors.
macro_rules! local_args {
    (
        $(#[$attr:meta])* $vis:vis struct $name:ident {
            required { $($(#[$ra:meta])* $rv:vis $r:ident: $rt:ty => $rs:tt,)+ }
            optional { $($(#[$oa:meta])* $ov:vis $o:ident: $ot:ty => $os:tt,)* }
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
pub mod computer_use;
pub mod edit;
pub mod read;
pub mod view_image;

use std::{fs, path::Path, sync::LazyLock, time::SystemTime};

use sha2::{Digest, Sha256};

use crate::registry::LocalToolRegistry;

pub fn register_default_tools(registry: &LocalToolRegistry) {
    registry.register(read::ReadTool);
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
