//! Seatbelt policy for one process domain: deny by default, read-only
//! system and toolchain roots, one workspace that is writable or read-only
//! with granted output subtrees, writable scratch, and
//! protected runtime state denied everywhere, including names nested inside
//! granted roots. Later SBPL rules win, so protected denials come last;
//! `Allowances` add executables, network and services after them.
use std::{
    path::{Path, PathBuf},
    process::Command,
};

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

/// What a domain may do beyond files; the default allows any executable and nothing else.
#[derive(Debug, Clone, Default)]
pub struct Allowances {
    /// Executables the domain may run; `None` allows any.
    pub exec_only: Option<Vec<PathBuf>>,
    pub network: Network,
    /// Reading user preferences of these domains; `Some` allows the preferences daemon.
    pub preferences: Option<Vec<String>>,
    /// Global Mach services beyond those `network` and `preferences` need.
    pub mach_services: Vec<String>,
    /// Trees inside granted roots that stay read-only.
    pub write_denied: Vec<PathBuf>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Network {
    #[default]
    None,
    /// Outbound TCP to port 443 and DNS.
    Https,
    /// `Https`, plus listening on and connecting to loopback ports.
    HttpsAndLoopback,
}

pub const SANDBOX_EXEC: &str = "/usr/bin/sandbox-exec";

/// `sandbox-exec` set up to run `program` under `profile`; add its arguments.
pub fn sandbox_command(profile: &str, program: &Path) -> Command {
    let mut command = Command::new(SANDBOX_EXEC);
    command.arg("-p").arg(profile).arg(program);
    command
}

/// `text` as an SBPL string literal; quotes, backslashes and control characters are refused.
pub fn sbpl_string(text: &str) -> Result<String, String> {
    if text
        .chars()
        .any(|c| c.is_control() || c == '"' || c == '\\')
    {
        return Err(format!("{text:?} cannot be quoted for Seatbelt"));
    }
    Ok(format!("\"{text}\""))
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
    if !path.is_absolute() || text == "/" {
        return Err(format!("{text} cannot be granted"));
    }
    if path.components().any(|c| c.as_os_str() == "..") {
        return Err(format!("{text} is not normalized"));
    }
    sbpl_string(text).map_err(|_| format!("{text} cannot be granted"))
}

fn protected_name(path: &Path) -> bool {
    path.components()
        .any(|c| PROTECTED_NAMES.iter().any(|name| c.as_os_str() == *name))
}

/// Compiles `grant` with the default `Allowances`.
pub fn compile(grant: &DomainGrant) -> Result<CompiledPolicy, String> {
    compile_with(grant, &Allowances::default())
}

/// Compiles `grant`; roots must already be canonical. A writable root
/// inside protected state is refused rather than silently emptied.
pub fn compile_with(grant: &DomainGrant, allow: &Allowances) -> Result<CompiledPolicy, String> {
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
    let mut profile = String::from("(version 1)\n(deny default)\n(allow process-fork)\n");
    if allow.exec_only.is_none() {
        profile.push_str("(allow process-exec*)\n");
    }
    profile.push_str(
        "(allow sysctl-read)\n(allow signal (target same-sandbox))\n(allow file-read-metadata)\n\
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
    push_allowances(&mut profile, allow)?;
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

/// A long-lived service domain: reads stay open like the shell fence, writes are confined to
/// `writable`, `protected` is closed, and the network is `network`.
#[derive(Debug, Clone)]
pub struct ServiceGrant {
    /// Canonical roots where writes are allowed; the first is the service's workspace.
    pub writable: Vec<PathBuf>,
    /// Canonical trees that can be neither read nor written.
    pub protected: Vec<PathBuf>,
    pub network: Network,
    /// The Supervisor domain: its paired control name is denied so label membership holds
    /// under an allow-default profile.
    pub domain: String,
}

/// Compiles a service domain. The workspace may sit under a `.rushdino` folder of a project, so
/// `PROTECTED_NAMES` is not applied; `protected` names the runtime state instead.
pub fn compile_service(grant: &ServiceGrant) -> Result<CompiledPolicy, String> {
    let Some(workspace) = grant.writable.first() else {
        return Err("a service needs a workspace".into());
    };
    for root in &grant.writable {
        if let Some(protected) = grant.protected.iter().find(|p| root.starts_with(p)) {
            return Err(format!(
                "{} is inside protected {}",
                root.display(),
                protected.display()
            ));
        }
    }
    if grant.domain.is_empty() || !grant.domain.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("domain {:?} is not a hex identifier", grant.domain));
    }
    let mut profile = String::from(
        "(version 1)\n(allow default)\n(deny signal)\n(allow signal (target same-sandbox))\n\
         (deny network*)\n(deny file-write* (subpath \"/\"))\n",
    );
    profile.push_str("(allow file-write*");
    for root in &grant.writable {
        profile.push_str(&format!(" (subpath {})", literal(root)?));
    }
    profile.push_str(")\n");
    profile.push_str(
        "(allow file-write* file-ioctl (literal \"/dev/null\") (literal \"/dev/zero\") \
         (literal \"/dev/tty\") (literal \"/dev/dtracehelper\"))\n",
    );
    for root in &grant.protected {
        profile.push_str(&format!(
            "(deny file-read* file-write* (subpath {}))\n",
            literal(root)?
        ));
    }
    profile.push_str(&format!(
        "(deny mach-lookup (global-name {}))\n",
        sbpl_string(&format!("org.rushdino.control.{}", grant.domain))?
    ));
    push_allowances(
        &mut profile,
        &Allowances {
            network: grant.network,
            ..Allowances::default()
        },
    )?;
    let canonical = json!({
        "service": workspace,
        "writable": grant.writable,
        "protected": grant.protected,
        "network": format!("{:?}", grant.network),
    });
    Ok(CompiledPolicy {
        profile,
        grant_sha256: format!("{:x}", Sha256::digest(canonical.to_string().as_bytes())),
    })
}

fn push_allowances(profile: &mut String, allow: &Allowances) -> Result<(), String> {
    for program in allow.exec_only.iter().flatten() {
        profile.push_str(&format!(
            "(allow process-exec* (literal {}))\n",
            literal(program)?
        ));
    }
    for root in &allow.write_denied {
        profile.push_str(&format!(
            "(deny file-write* (subpath {}))\n",
            literal(root)?
        ));
    }
    if allow.network != Network::None {
        profile.push_str("(allow network-outbound (remote tcp \"*:443\"))\n");
        if allow.network == Network::HttpsAndLoopback {
            profile.push_str(
                "(allow network-outbound (remote tcp \"localhost:*\"))\n\
                 (allow network-bind (local tcp \"localhost:*\"))\n\
                 (allow network-inbound (local tcp \"localhost:*\"))\n",
            );
        }
        profile.push_str(
            "(allow network-outbound (literal \"/private/var/run/mDNSResponder\"))\n\
             (allow mach-lookup (global-name \"com.apple.mDNSResponder\"))\n",
        );
    }
    if let Some(domains) = &allow.preferences {
        profile.push_str(
            "(allow mach-lookup (global-name \"com.apple.cfprefsd.daemon\") \
             (global-name \"com.apple.cfprefsd.agent\") (local-name \"com.apple.cfprefsd.agent\"))\n",
        );
        for domain in domains {
            profile.push_str(&format!(
                "(allow user-preference-read (preference-domain {}))\n",
                sbpl_string(domain)?
            ));
        }
        profile
            .push_str("(allow ipc-posix-shm-read* (ipc-posix-name-prefix \"apple.cfprefs.\"))\n");
    }
    for service in &allow.mach_services {
        profile.push_str(&format!(
            "(allow mach-lookup (global-name {}))\n",
            sbpl_string(service)?
        ));
    }
    Ok(())
}

#[cfg(test)]
#[path = "confinement_tests.rs"]
mod tests;
