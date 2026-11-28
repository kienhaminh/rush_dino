use std::path::PathBuf;

use rushdino_security::confinement::sbpl_string;

use super::{Confinement, Fence};

#[cfg(unix)]
pub(super) fn validate_protected_links(fence: &Fence) -> std::result::Result<(), String> {
    use std::os::unix::fs::MetadataExt;

    for path in &fence.protected {
        if !matches!(
            path.file_name().and_then(|name| name.to_str()),
            Some("config.toml" | "config.tmp" | "config.lock" | "credentials.toml")
        ) {
            continue;
        }
        match std::fs::metadata(path) {
            Ok(metadata) if metadata.is_file() && metadata.nlink() == 1 => {}
            Ok(_) => {
                return Err(format!(
                    "protected file has an unsafe type or links: {}",
                    path.display()
                ))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                match std::fs::symlink_metadata(path) {
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    _ => {
                        return Err(format!(
                            "protected file cannot be inspected: {}",
                            path.display()
                        ))
                    }
                }
            }
            Err(_) => {
                return Err(format!(
                    "protected file cannot be inspected: {}",
                    path.display()
                ))
            }
        }
    }
    Ok(())
}

#[cfg(not(unix))]
pub(super) fn validate_protected_links(_fence: &Fence) -> std::result::Result<(), String> {
    Err("protected file links cannot be checked on this platform".to_owned())
}

#[cfg_attr(target_os = "linux", allow(dead_code))]
pub(super) fn fence_profile(fence: &Fence) -> std::result::Result<String, String> {
    let writable = subpaths(&fence.writable)?;
    let mut rules = vec![
        "(version 1)".to_owned(),
        "(allow default)".to_owned(),
        "(deny file-write* (subpath \"/\"))".to_owned(),
        format!("(allow file-write* {writable})"),
        "(allow file-write* (literal \"/dev/null\") (literal \"/dev/zero\") (literal \"/dev/tty\") (literal \"/dev/dtracehelper\"))".to_owned(),
        "(allow file-write-data (regex #\"^/dev/(tty|pty|ttys)[a-z0-9]*$\"))".to_owned(),
    ];
    if !fence.protected.is_empty() {
        let protected = subpaths(&fence.protected)?;
        rules.push(format!("(deny file-read* file-write* {protected})"));
    }
    let mut ancestors = Vec::new();
    for protected in &fence.protected {
        let Some(parent) = protected.parent() else {
            continue;
        };
        for root in &fence.writable {
            let root = root.canonicalize().unwrap_or_else(|_| root.clone());
            if !parent.starts_with(&root) {
                continue;
            }
            for ancestor in parent
                .ancestors()
                .take_while(|path| path.starts_with(&root))
            {
                ancestors.push(ancestor.to_path_buf());
            }
        }
    }
    ancestors.sort();
    ancestors.dedup();
    if !ancestors.is_empty() {
        let literals = ancestors
            .iter()
            .map(|path| {
                let text = path
                    .to_str()
                    .ok_or_else(|| format!("{} is not UTF-8", path.display()))?;
                Ok(format!("(literal {})", sbpl_string(text)?))
            })
            .collect::<std::result::Result<Vec<_>, String>>()?
            .join(" ");
        rules.push(format!("(deny file-write-unlink {literals})"));
    }
    Ok(rules.join("\n") + "\n")
}

fn subpaths(roots: &[PathBuf]) -> std::result::Result<String, String> {
    roots
        .iter()
        .map(|root| {
            let text = root
                .to_str()
                .ok_or_else(|| format!("{} is not UTF-8", root.display()))?;
            Ok(format!("(subpath {})", sbpl_string(text)?))
        })
        .collect::<std::result::Result<Vec<_>, String>>()
        .map(|subpaths| subpaths.join(" "))
}

pub(super) fn profile(confinement: &Confinement) -> std::result::Result<String, String> {
    let mut rules = vec![
        "(version 1)".to_owned(),
        "(deny default)".to_owned(),
        "(allow process-fork)".to_owned(),
        "(allow process-exec*)".to_owned(),
        "(allow signal (target same-sandbox))".to_owned(),
        "(allow sysctl-read)".to_owned(),
        "(allow file-read*)".to_owned(),
    ];
    if !confinement.unreadable.is_empty() {
        rules.push(format!(
            "(deny file-read* {})",
            subpaths(&confinement.unreadable)?
        ));
    }
    let writable = subpaths(&confinement.writable)?;
    rules.push(format!("(allow file-read* {writable})"));
    rules.push(format!("(allow file-write* {writable})"));
    rules.push(
        "(allow file-write-data file-ioctl (literal \"/dev/null\") (literal \"/dev/zero\"))"
            .to_owned(),
    );
    Ok(rules.join("\n") + "\n")
}
