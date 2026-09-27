//! Seatbelt policy for one process domain: deny by default, read-only
//! system and toolchain roots, one workspace that is writable or read-only
//! with granted output subtrees, writable scratch, and
//! protected runtime state denied everywhere, including names nested inside
//! granted roots. Later SBPL rules win, so protected denials come last.
use std::path::{Path, PathBuf};

use serde_json::json;
use sha2::{Digest, Sha256};

/// Path components that are never readable or writable from a domain,
/// wherever they appear.
pub const PROTECTED_NAMES: [&str; 3] = [".rushdino", ".supervisor", "credentials.toml"];

const SYSTEM_READ: [&str; 6] = [
    "/System",
    "/usr",
    "/bin",
    "/sbin",
    "/dev",
    "/private/var/select",
];

#[derive(Debug, Clone)]
pub struct DomainGrant {
    pub workspace: PathBuf,
    pub scratch: PathBuf,
    pub read_roots: Vec<PathBuf>,
    /// Runtime homes, Supervisor state and other trees denied outright.
    pub protected: Vec<PathBuf>,
    /// When set, the workspace is read-only except these subtrees of it.
    pub outputs: Option<Vec<PathBuf>>,
}

#[derive(Debug, Clone)]
pub struct CompiledPolicy {
    pub profile: String,
    pub grant_sha256: String,
}

fn literal(path: &Path) -> Result<String, String> {
    let text = path
        .to_str()
        .ok_or_else(|| format!("{} is not UTF-8", path.display()))?;
    if !path.is_absolute()
        || text == "/"
        || text
            .chars()
            .any(|c| c.is_control() || c == '"' || c == '\\')
    {
        return Err(format!("{text} cannot be granted"));
    }
    if path.components().any(|c| c.as_os_str() == "..") {
        return Err(format!("{text} is not normalized"));
    }
    Ok(format!("\"{text}\""))
}

fn protected_name(path: &Path) -> bool {
    path.components()
        .any(|c| PROTECTED_NAMES.iter().any(|name| c.as_os_str() == *name))
}

/// Compiles `grant`; roots must already be canonical. A writable root
/// inside protected state is refused rather than silently emptied.
pub fn compile(grant: &DomainGrant) -> Result<CompiledPolicy, String> {
    let outputs = grant.outputs.as_deref().unwrap_or_default();
    for output in outputs {
        if !output.starts_with(&grant.workspace) || output == &grant.workspace {
            return Err(format!("{} is not inside the workspace", output.display()));
        }
    }
    for root in [&grant.workspace, &grant.scratch]
        .into_iter()
        .chain(outputs)
    {
        if protected_name(root) || grant.protected.iter().any(|p| root.starts_with(p)) {
            return Err(format!(
                "{} is inside protected runtime state",
                root.display()
            ));
        }
    }
    let mut profile = String::from(
        "(version 1)\n(deny default)\n(allow process-fork)\n(allow process-exec*)\n\
         (allow sysctl-read)\n(allow signal (target same-sandbox))\n(allow file-read-metadata)\n\
         (allow file-read-data (literal \"/\"))\n(allow file-write* file-ioctl (literal \"/dev/null\"))\n",
    );
    profile.push_str("(allow file-read* file-map-executable");
    for root in SYSTEM_READ {
        profile.push_str(&format!(" (subpath \"{root}\")"));
    }
    profile.push_str(")\n");
    for root in &grant.read_roots {
        profile.push_str(&format!(
            "(allow file-read* file-map-executable (subpath {}))\n",
            literal(root)?
        ));
    }
    let writable: Vec<&PathBuf> = match &grant.outputs {
        Some(outputs) => {
            profile.push_str(&format!(
                "(allow file-read* file-map-executable (subpath {}))\n",
                literal(&grant.workspace)?
            ));
            std::iter::once(&grant.scratch).chain(outputs).collect()
        }
        None => vec![&grant.workspace, &grant.scratch],
    };
    for root in writable {
        profile.push_str(&format!(
            "(allow file-read* file-write* file-map-executable (subpath {}))\n",
            literal(root)?
        ));
    }
    for root in &grant.protected {
        profile.push_str(&format!(
            "(deny file-read* file-write* (subpath {}))\n",
            literal(root)?
        ));
    }
    for name in PROTECTED_NAMES {
        let escaped = name.replace('.', "\\.");
        profile.push_str(&format!(
            "(deny file-read* file-write* (regex #\"/{escaped}(/|$)\"))\n"
        ));
    }
    let mut canonical = json!({
        "workspace": grant.workspace,
        "scratch": grant.scratch,
        "readRoots": grant.read_roots,
        "protected": grant.protected,
        "protectedNames": PROTECTED_NAMES,
    });
    if let Some(outputs) = &grant.outputs {
        canonical["outputs"] = json!(outputs);
    }
    Ok(CompiledPolicy {
        profile,
        grant_sha256: format!("{:x}", Sha256::digest(canonical.to_string().as_bytes())),
    })
}
