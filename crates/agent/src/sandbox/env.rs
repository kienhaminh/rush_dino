//! Environment variable scrubbing for sandboxed child processes.

use std::{collections::BTreeMap, path::Path};

use super::policy::SandboxPolicy;

const SAFE_ENV_KEYS: &[&str] = &[
    "PATH",
    "HOME",
    "USER",
    "LOGNAME",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "TERM",
    "TMPDIR",
    "SHELL",
    "CARGO_HOME",
    "RUSTUP_HOME",
    "GOPATH",
    "NVM_DIR",
    "XDG_CACHE_HOME",
    "XDG_CONFIG_HOME",
    #[cfg(windows)]
    "SystemRoot",
    #[cfg(windows)]
    "COMSPEC",
    #[cfg(windows)]
    "PATHEXT",
    #[cfg(windows)]
    "USERPROFILE",
    #[cfg(windows)]
    "TEMP",
    #[cfg(windows)]
    "TMP",
];

const BLOCKED_KEY_PREFIXES: &[&str] = &[
    "RUSH_DINO_",
    "RUSHDINO_",
    "AWS_",
    "ANTHROPIC_",
    "OPENAI_",
    "GOOGLE_API_",
    "GEMINI_",
    "AZURE_",
    "GCP_",
];

const BLOCKED_KEY_SUFFIXES: &[&str] = &[
    "_API_KEY",
    "_TOKEN",
    "_SECRET",
    "_PASSWORD",
    "_PASSWD",
    "_CREDENTIAL",
    "_CREDENTIALS",
    "_PRIVATE_KEY",
];

const BLOCKED_EXACT_KEYS: &[&str] = &[
    "GITHUB_TOKEN",
    "GH_TOKEN",
    "NPM_TOKEN",
    "CARGO_REGISTRY_TOKEN",
    "SSH_AUTH_SOCK",
    "SSH_AGENT_PID",
    "KUBECONFIG",
    "DOCKER_AUTH_CONFIG",
];

/// Builds a clean environment map from `host_env`, keeping only explicitly allowlisted
/// non-secret variables and verifying `XDG_CONFIG_HOME` does not point into a Zone 0 path.
pub fn scrub_env(
    host_env: &[(String, String)],
    policy: Option<&SandboxPolicy>,
) -> BTreeMap<String, String> {
    let mut clean = BTreeMap::new();

    for (key, value) in host_env {
        if !is_allowed_env_key(key) {
            continue;
        }
        if key == "XDG_CONFIG_HOME" && !is_safe_xdg_config_home(value, policy) {
            continue;
        }
        clean.insert(key.clone(), value.clone());
    }

    clean
}

/// Attaches local egress proxy environment variables onto a scrubbed environment map.
pub(crate) fn apply_proxy_env(env: &mut BTreeMap<String, String>, proxy_port: u16) {
    let proxy_url = format!("http://127.0.0.1:{proxy_port}");
    for key in [
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
        "http_proxy",
        "https_proxy",
        "all_proxy",
    ] {
        env.insert(key.to_owned(), proxy_url.clone());
    }
    env.insert("NO_PROXY".to_owned(), String::new());
    env.insert("no_proxy".to_owned(), String::new());
}

fn is_allowed_env_key(key: &str) -> bool {
    let upper = key.to_ascii_uppercase();
    if BLOCKED_EXACT_KEYS.contains(&upper.as_str()) {
        return false;
    }
    if BLOCKED_KEY_PREFIXES
        .iter()
        .any(|prefix| upper.starts_with(prefix))
    {
        return false;
    }
    if BLOCKED_KEY_SUFFIXES
        .iter()
        .any(|suffix| upper.ends_with(suffix))
    {
        return false;
    }
    SAFE_ENV_KEYS.contains(&key)
}

fn is_safe_xdg_config_home(value: &str, policy: Option<&SandboxPolicy>) -> bool {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return false;
    }
    let Some(policy) = policy else {
        return true;
    };
    let path = Path::new(trimmed);
    !policy.is_zone0_read_denied(path) && !path.starts_with(policy.rushdino_home())
}
