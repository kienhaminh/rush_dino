//! 3-Layer Configurable Zone Policy Engine (Zone 0 Core/Secret/Custom, Zone 1 Allow, Zone 2 Ask).

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

use rushdino_common::config::SandboxSection;

use super::{
    store::GrantKind,
    zones::{
        PathRule, canonicalize_path, expand_tilde, find_git_repo_root, host_matches_pattern,
        is_blanket_root, is_forbidden_host, normalize_host, path_is_within,
    },
};
use crate::constants::SANDBOX_DEFAULT_DEV_HOSTS;

/// Security zone classification for an access decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zone {
    /// Immutable Layer 1 core protection (RushDino credentials/DB/config, OS keychains, shell RC, system dirs).
    Zone0Core,
    /// Layer 2 smart secret discovery, presets, or generic secret patterns.
    Zone0Secret,
    /// Layer 3 user-configured `deny_read` / `deny_write`.
    Zone0Custom,
    /// Net Zone 0 private/loopback/metadata destination.
    NetZone0,
}

/// Result of evaluating a filesystem read/write or network host request against sandbox policy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccessDecision {
    Allow,
    Deny {
        zone: Zone,
        reason: String,
    },
    NeedsGrant {
        kind: GrantKind,
        value: String,
        reason: String,
    },
}

impl AccessDecision {
    pub fn is_allowed(&self) -> bool {
        matches!(self, Self::Allow)
    }
}

/// Effective turn-scoped grant overlays on top of static `SandboxPolicy`.
#[derive(Debug, Clone, Default)]
pub(crate) struct TurnGrants {
    pub(crate) write_paths: Vec<PathBuf>,
    pub(crate) allow_hosts: Vec<String>,
}

/// Snapshot of resolved rules passed to OS-level confinement backends (`os/macos.rs`, `os/linux.rs`).
#[derive(Debug, Clone)]
pub(crate) struct OsPolicySpec {
    pub(crate) layer2_deny_read_paths: Vec<PathBuf>,
    pub(crate) dotenv_preset_enabled: bool,
    pub(crate) generic_secret_patterns_enabled: bool,
    pub(crate) layer3_allow_read: Vec<PathRule>,
    pub(crate) layer3_deny_read: Vec<PathRule>,
    pub(crate) layer3_deny_write: Vec<PathRule>,
    pub(crate) layer1_deny_read_paths: Vec<PathBuf>,
    pub(crate) layer1_deny_write_paths: Vec<PathBuf>,
    pub(crate) var_system_roots: Vec<PathBuf>,
    pub(crate) var_exceptions: Vec<PathBuf>,
    pub(crate) zone1_write_paths: Vec<PathBuf>,
}

/// Immutable compiled 3-layer sandbox policy for one RushDino runtime.
#[derive(Debug, Clone)]
pub struct SandboxPolicy {
    home_dir: PathBuf,
    rushdino_home: PathBuf,
    work_dir: PathBuf,
    temp_dirs: Vec<PathBuf>,
    dev_caches: Vec<PathBuf>,

    // Layer 1 (Core Hard-Deny — NEVER overridable)
    layer1_deny_rw: Vec<PathBuf>,
    layer1_deny_write: Vec<PathBuf>,
    var_system_roots: Vec<PathBuf>,

    // Layer 2 (Smart Secret Discovery + Presets + Generic Patterns)
    layer2_secret_paths: Vec<PathBuf>,
    dotenv_enabled: bool,

    // Layer 3 (User config overrides)
    layer3_deny_read: Vec<PathRule>,
    layer3_deny_write: Vec<PathRule>,
    layer3_allow_read: Vec<PathRule>,
    allow_hosts: Vec<String>,
}

impl SandboxPolicy {
    /// Compiles a 3-layer policy from resolved home/work/temp directories, host env snapshot
    /// (captured BEFORE scrubbing), and `[sandbox]` config section.
    pub fn compile(
        home_dir: &Path,
        rushdino_home: &Path,
        work_dir: &Path,
        temp_dirs: &[PathBuf],
        host_env: &[(String, String)],
        section: &SandboxSection,
    ) -> Self {
        let home = canonicalize_path(home_dir);
        let rd_home = canonicalize_path(rushdino_home);
        let work = canonicalize_path(work_dir);

        let mut canonical_temps: Vec<PathBuf> =
            temp_dirs.iter().map(|p| canonicalize_path(p)).collect();
        dedup_paths(&mut canonical_temps);

        let layer1_deny_rw = build_layer1_deny_rw(&home, &rd_home);
        let layer1_deny_write = build_layer1_deny_write(&home, &rd_home);
        let mut var_system_roots = vec![canonicalize_path(Path::new("/var"))];
        let raw_var = PathBuf::from("/var");
        if !var_system_roots.contains(&raw_var) {
            var_system_roots.push(raw_var);
        }

        let active_presets: HashSet<String> = section
            .presets
            .iter()
            .map(|p| p.trim().to_ascii_lowercase())
            .filter(|p| !p.is_empty())
            .collect();

        let dotenv_enabled = active_presets.contains("dotenv");
        let mut layer2_secret_paths = discover_env_secrets(&home, host_env);
        layer2_secret_paths.extend(build_preset_paths(&home, &active_presets));
        dedup_paths(&mut layer2_secret_paths);

        let dev_caches = build_dev_caches(&home, host_env);

        let layer3_deny_read = section
            .deny_read
            .iter()
            .filter_map(|r| PathRule::parse(r, &home))
            .collect();
        let layer3_deny_write = section
            .deny_write
            .iter()
            .filter_map(|r| PathRule::parse(r, &home))
            .collect();
        let layer3_allow_read = section
            .allow_read
            .iter()
            .filter_map(|r| PathRule::parse(r, &home))
            .collect();
        let allow_hosts = section
            .allow_hosts
            .iter()
            .map(|h| h.trim().to_ascii_lowercase())
            .filter(|h| !h.is_empty())
            .collect();

        Self {
            home_dir: home,
            rushdino_home: rd_home,
            work_dir: work,
            temp_dirs: canonical_temps,
            dev_caches,
            layer1_deny_rw,
            layer1_deny_write,
            var_system_roots,
            layer2_secret_paths,
            dotenv_enabled,
            layer3_deny_read,
            layer3_deny_write,
            layer3_allow_read,
            allow_hosts,
        }
    }

    pub fn home_dir(&self) -> &Path {
        &self.home_dir
    }

    pub fn rushdino_home(&self) -> &Path {
        &self.rushdino_home
    }

    pub fn work_dir(&self) -> &Path {
        &self.work_dir
    }

    /// Evaluates read access to `path` using strict layer precedence:
    /// Layer 1 Core > Layer 3 `deny_read` > Layer 3 `allow_read` > Layer 2 Secrets > Zone 1 Allow.
    pub fn check_read(&self, path: &Path) -> AccessDecision {
        let canon = canonicalize_path(path);

        if let Some(reason) = self.match_layer1_read_deny(&canon) {
            return AccessDecision::Deny {
                zone: Zone::Zone0Core,
                reason,
            };
        }

        if self.matches_layer3_deny_read(&canon) {
            return AccessDecision::Deny {
                zone: Zone::Zone0Custom,
                reason: format!("read denied by [sandbox].deny_read: {}", canon.display()),
            };
        }

        if self.matches_layer3_allow_read(&canon) {
            return AccessDecision::Allow;
        }

        if let Some(reason) = self.match_layer2_secret(&canon) {
            return AccessDecision::Deny {
                zone: Zone::Zone0Secret,
                reason,
            };
        }

        AccessDecision::Allow
    }

    /// Evaluates write access to `path` with optional per-turn grants.
    pub(crate) fn check_write_with_grants(
        &self,
        path: &Path,
        grants: &TurnGrants,
    ) -> AccessDecision {
        let canon = canonicalize_path(path);

        // Layer 1 Core Hard-Deny ALWAYS wins (both read-write denies and write-only denies).
        if let Some(reason) = self.match_layer1_read_deny(&canon) {
            return AccessDecision::Deny {
                zone: Zone::Zone0Core,
                reason,
            };
        }
        if let Some(reason) = self.match_layer1_write_deny(&canon) {
            return AccessDecision::Deny {
                zone: Zone::Zone0Core,
                reason,
            };
        }

        // Layer 3 explicit denies.
        if self.matches_layer3_deny_write(&canon) || self.matches_layer3_deny_read(&canon) {
            return AccessDecision::Deny {
                zone: Zone::Zone0Custom,
                reason: format!("write denied by [sandbox] deny rules: {}", canon.display()),
            };
        }

        // Layer 2 secrets are also never writable (unless preset disabled).
        if let Some(reason) = self.match_layer2_secret(&canon) {
            return AccessDecision::Deny {
                zone: Zone::Zone0Secret,
                reason,
            };
        }

        // Zone 1 Default Allow: work_dir, temp dirs, dev caches, persisted + turn grants.
        if path_is_within(&canon, &self.work_dir) {
            return AccessDecision::Allow;
        }
        if self.temp_dirs.iter().any(|t| path_is_within(&canon, t)) {
            return AccessDecision::Allow;
        }
        if self.dev_caches.iter().any(|c| path_is_within(&canon, c)) {
            return AccessDecision::Allow;
        }
        if grants.write_paths.iter().any(|g| path_is_within(&canon, g)) {
            return AccessDecision::Allow;
        }

        // Zone 2: Ask-to-Write.
        let grant_value = self.suggest_write_grant_value(&canon);
        AccessDecision::NeedsGrant {
            kind: GrantKind::Path,
            value: grant_value.display().to_string(),
            reason: format!(
                "write outside Zone 1 requires approval: {}",
                canon.display()
            ),
        }
    }

    /// Evaluates write access without turn grants.
    pub fn check_write(&self, path: &Path) -> AccessDecision {
        self.check_write_with_grants(path, &TurnGrants::default())
    }

    /// Evaluates outbound host access with optional turn/persisted host grants.
    pub(crate) fn check_host_with_grants(&self, host: &str, grants: &TurnGrants) -> AccessDecision {
        let Some(norm) = normalize_host(host) else {
            return AccessDecision::Deny {
                zone: Zone::NetZone0,
                reason: format!("invalid destination host: '{host}'"),
            };
        };

        // Net Zone 0: hard-deny loopback, local, private, CGNAT, metadata IPs.
        if is_forbidden_host(&norm) {
            return AccessDecision::Deny {
                zone: Zone::NetZone0,
                reason: format!("blocked private/loopback destination: {norm}"),
            };
        }

        // Net Zone 1: default dev hosts, config allow_hosts, persisted & turn grants.
        if SANDBOX_DEFAULT_DEV_HOSTS
            .iter()
            .any(|allowed| host_matches_pattern(&norm, allowed))
        {
            return AccessDecision::Allow;
        }
        if self
            .allow_hosts
            .iter()
            .any(|allowed| host_matches_pattern(&norm, allowed))
        {
            return AccessDecision::Allow;
        }
        if grants
            .allow_hosts
            .iter()
            .any(|allowed| host_matches_pattern(&norm, allowed))
        {
            return AccessDecision::Allow;
        }

        // Net Zone 2: ask operator.
        AccessDecision::NeedsGrant {
            kind: GrantKind::Host,
            value: norm.clone(),
            reason: format!("outbound connection to '{norm}' requires approval"),
        }
    }

    /// Evaluates outbound host access without turn grants.
    pub fn check_host(&self, host: &str) -> AccessDecision {
        self.check_host_with_grants(host, &TurnGrants::default())
    }

    /// Returns true if `canonical` is denied for reading under Zone 0 (Layer 1, 2, or 3).
    pub(crate) fn is_zone0_read_denied(&self, canonical: &Path) -> bool {
        matches!(self.check_read(canonical), AccessDecision::Deny { .. })
    }

    /// Returns true if `canonical` is denied for writing under Zone 0 (Layer 1, 2, or 3).
    pub(crate) fn is_zone0_write_denied(&self, canonical: &Path) -> bool {
        self.match_layer1_read_deny(canonical).is_some()
            || self.match_layer1_write_deny(canonical).is_some()
            || self.matches_layer3_deny_write(canonical)
            || self.matches_layer3_deny_read(canonical)
            || self.match_layer2_secret(canonical).is_some()
    }

    /// Validates whether `kind`/`value` may ever be persisted as a grant or pending approval.
    /// Rejects all Zone 0 paths, blanket roots (`/` or `$HOME`), and private/loopback hosts.
    pub(crate) fn validate_grantable(
        &self,
        kind: GrantKind,
        raw_value: &str,
    ) -> Result<String, String> {
        match kind {
            GrantKind::Path => {
                let trimmed = raw_value.trim();
                if trimmed.is_empty() {
                    return Err("grant path must not be empty".to_owned());
                }
                let expanded = expand_tilde(trimmed, &self.home_dir);
                let canon = canonicalize_path(&expanded);
                if is_blanket_root(&canon, &self.home_dir) {
                    return Err(format!(
                        "cannot grant blanket root directory '{}'",
                        canon.display()
                    ));
                }
                if self.is_zone0_read_denied(&canon) || self.is_zone0_write_denied(&canon) {
                    return Err(format!(
                        "cannot grant Zone 0 protected path '{}'",
                        canon.display()
                    ));
                }
                Ok(canon.display().to_string())
            }
            GrantKind::Host => {
                let Some(norm) = normalize_host(raw_value) else {
                    return Err(format!("invalid host '{raw_value}'"));
                };
                if is_forbidden_host(&norm) {
                    return Err(format!("cannot grant private or loopback host '{norm}'"));
                }
                Ok(norm)
            }
        }
    }

    /// Builds the OS confinement specification for a shell execution with the given turn grants.
    pub(crate) fn os_spec(&self, grants: &TurnGrants) -> OsPolicySpec {
        let mut zone1_write_paths = Vec::new();
        zone1_write_paths.push(self.work_dir.clone());
        zone1_write_paths.extend(self.temp_dirs.iter().cloned());
        zone1_write_paths.extend(self.dev_caches.iter().cloned());
        zone1_write_paths.extend(grants.write_paths.iter().cloned());
        dedup_paths(&mut zone1_write_paths);

        OsPolicySpec {
            layer2_deny_read_paths: self.layer2_secret_paths.clone(),
            dotenv_preset_enabled: self.dotenv_enabled,
            generic_secret_patterns_enabled: true,
            layer3_allow_read: self.layer3_allow_read.clone(),
            layer3_deny_read: self.layer3_deny_read.clone(),
            layer3_deny_write: self.layer3_deny_write.clone(),
            layer1_deny_read_paths: self.layer1_deny_rw.clone(),
            layer1_deny_write_paths: self.layer1_deny_write.clone(),
            var_system_roots: self.var_system_roots.clone(),
            var_exceptions: self.temp_dirs.clone(),
            zone1_write_paths,
        }
    }

    /// Collects all hosts allowed for a turn (Net Zone 1 default + config + grants).
    pub(crate) fn effective_allow_hosts(&self, grants: &TurnGrants) -> Vec<String> {
        let mut out: Vec<String> = SANDBOX_DEFAULT_DEV_HOSTS
            .iter()
            .map(|h| (*h).to_owned())
            .collect();
        out.extend(self.allow_hosts.iter().cloned());
        out.extend(grants.allow_hosts.iter().cloned());
        let mut seen = HashSet::new();
        out.retain(|h| seen.insert(h.clone()));
        out
    }

    fn match_layer1_read_deny(&self, canon: &Path) -> Option<String> {
        for denied in &self.layer1_deny_rw {
            if path_is_within(canon, denied) {
                return Some(format!(
                    "Zone 0 Core hard-deny protects '{}'",
                    denied.display()
                ));
            }
        }
        None
    }

    fn match_layer1_write_deny(&self, canon: &Path) -> Option<String> {
        for denied in &self.layer1_deny_write {
            if path_is_within(canon, denied) {
                return Some(format!(
                    "Zone 0 Core write-deny protects '{}'",
                    denied.display()
                ));
            }
        }
        // `/etc/cron*` and `/private/etc/cron*` (covered by `/etc` above too, checked explicitly).
        if let Some(parent) = canon.parent()
            && (parent == Path::new("/etc") || parent == Path::new("/private/etc"))
            && canon
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("cron"))
        {
            return Some(format!(
                "Zone 0 Core write-deny protects '{}'",
                canon.display()
            ));
        }
        // `/var` (and `/private/var`) EXCEPT configured temp dirs (`/private/tmp`, `/private/var/tmp`, `$TMPDIR`).
        if self
            .var_system_roots
            .iter()
            .any(|v| path_is_within(canon, v))
            && !self.temp_dirs.iter().any(|t| path_is_within(canon, t))
        {
            return Some(format!(
                "Zone 0 Core write-deny protects system directory '{}'",
                canon.display()
            ));
        }
        None
    }

    fn match_layer2_secret(&self, canon: &Path) -> Option<String> {
        for secret in &self.layer2_secret_paths {
            if path_is_within(canon, secret) {
                return Some(format!("Zone 0 Secret protects '{}'", secret.display()));
            }
        }
        if let Some(name) = canon.file_name().and_then(|n| n.to_str()) {
            let lower = name.to_ascii_lowercase();
            if self.dotenv_enabled && is_secret_dotenv(&lower) {
                return Some(format!("Zone 0 dotenv preset protects '{name}'"));
            }
            if is_generic_secret_filename(&lower) {
                return Some(format!("Zone 0 secret filename rule protects '{name}'"));
            }
        }
        None
    }

    fn matches_layer3_deny_read(&self, canon: &Path) -> bool {
        self.layer3_deny_read.iter().any(|r| r.matches(canon))
    }

    fn matches_layer3_deny_write(&self, canon: &Path) -> bool {
        self.layer3_deny_write.iter().any(|r| r.matches(canon))
    }

    fn matches_layer3_allow_read(&self, canon: &Path) -> bool {
        self.layer3_allow_read.iter().any(|r| r.matches(canon))
    }

    fn suggest_write_grant_value(&self, canon: &Path) -> PathBuf {
        if let Some(repo) = find_git_repo_root(canon)
            && !is_blanket_root(&repo, &self.home_dir)
            && !self.is_zone0_write_denied(&repo)
            && !self.is_zone0_read_denied(&repo)
        {
            return repo;
        }
        if canon.is_dir() && !is_blanket_root(canon, &self.home_dir) {
            return canon.to_path_buf();
        }
        if let Some(parent) = canon.parent() {
            let parent_canon = canonicalize_path(parent);
            if !is_blanket_root(&parent_canon, &self.home_dir)
                && !self.is_zone0_write_denied(&parent_canon)
                && !self.is_zone0_read_denied(&parent_canon)
            {
                return parent_canon;
            }
        }
        canon.to_path_buf()
    }
}

fn is_secret_dotenv(lower_name: &str) -> bool {
    if lower_name == ".env" {
        return true;
    }
    if lower_name.starts_with(".env.") {
        return !matches!(lower_name, ".env.example" | ".env.sample" | ".env.template");
    }
    false
}

fn is_generic_secret_filename(lower_name: &str) -> bool {
    matches!(lower_name, "id_rsa" | "id_ed25519")
        || lower_name.ends_with(".pem")
        || lower_name.ends_with(".p12")
        || lower_name.ends_with(".pfx")
}

fn build_layer1_deny_rw(home: &Path, rd_home: &Path) -> Vec<PathBuf> {
    let mut paths = vec![
        rd_home.join("credentials.toml"),
        rd_home.join("sessions.db"),
        rd_home.join("sessions.db-wal"),
        rd_home.join("sessions.db-shm"),
        rd_home.join("data.db"),
        rd_home.join("data.db-wal"),
        rd_home.join("data.db-shm"),
        home.join("Library/Keychains"),
        PathBuf::from("/Library/Keychains"),
        home.join(".local/share/keyrings"),
    ];
    for p in &mut paths {
        *p = canonicalize_path(p);
    }
    dedup_paths(&mut paths);
    paths
}

fn build_layer1_deny_write(home: &Path, rd_home: &Path) -> Vec<PathBuf> {
    let mut paths = vec![
        rd_home.join("config.toml"),
        rd_home.join("plugins"),
        // Shell startup files
        home.join(".zshrc"),
        home.join(".zshenv"),
        home.join(".zprofile"),
        home.join(".zlogin"),
        home.join(".bashrc"),
        home.join(".bash_profile"),
        home.join(".profile"),
        home.join(".config/fish/config.fish"),
        // OS persistence
        home.join("Library/LaunchAgents"),
        PathBuf::from("/Library/LaunchAgents"),
        PathBuf::from("/Library/LaunchDaemons"),
        home.join(".config/systemd/user"),
        home.join(".config/autostart"),
        // OS system directories (except `/var`, handled with temp exceptions)
        PathBuf::from("/System"),
        PathBuf::from("/usr"),
        PathBuf::from("/bin"),
        PathBuf::from("/sbin"),
        PathBuf::from("/etc"),
        PathBuf::from("/private/etc"),
        PathBuf::from("/Library"),
        PathBuf::from("/Applications"),
    ];
    for p in &mut paths {
        *p = canonicalize_path(p);
    }
    dedup_paths(&mut paths);
    paths
}

fn discover_env_secrets(home: &Path, host_env: &[(String, String)]) -> Vec<PathBuf> {
    let mut secrets = Vec::new();
    let sep = if cfg!(windows) { ';' } else { ':' };

    for (key, val) in host_env {
        let trimmed = val.trim();
        if trimmed.is_empty() {
            continue;
        }
        match key.as_str() {
            "KUBECONFIG" => {
                for entry in trimmed.split(sep) {
                    let e = entry.trim();
                    if !e.is_empty() {
                        secrets.push(canonicalize_path(&expand_tilde(e, home)));
                    }
                }
            }
            "AWS_SHARED_CREDENTIALS_FILE"
            | "AWS_CONFIG_FILE"
            | "DOCKER_CONFIG"
            | "GNUPGHOME"
            | "NPM_CONFIG_USERCONFIG" => {
                secrets.push(canonicalize_path(&expand_tilde(trimmed, home)));
            }
            "CARGO_HOME" => {
                let cargo_home = canonicalize_path(&expand_tilde(trimmed, home));
                secrets.push(cargo_home.join("credentials"));
                secrets.push(cargo_home.join("credentials.toml"));
            }
            _ => {}
        }
    }

    dedup_paths(&mut secrets);
    secrets
}

fn build_preset_paths(home: &Path, presets: &HashSet<String>) -> Vec<PathBuf> {
    let mut out = Vec::new();

    if presets.contains("ssh") {
        out.push(home.join(".ssh"));
    }

    if presets.contains("cloud") {
        out.extend([
            home.join(".aws"),
            home.join(".kube"),
            home.join(".config/gcloud"),
            home.join(".azure"),
            home.join(".docker/config.json"),
            home.join(".config/gh/hosts.yml"),
        ]);
    }

    if presets.contains("package_tokens") {
        out.extend([
            home.join(".netrc"),
            home.join(".git-credentials"),
            home.join(".npmrc"),
            home.join(".pypirc"),
            home.join(".cargo/credentials"),
            home.join(".cargo/credentials.toml"),
            home.join(".1password"),
            home.join(".password-store"),
        ]);
    }

    if presets.contains("browsers") {
        out.extend([
            // macOS
            home.join("Library/Application Support/Google/Chrome"),
            home.join("Library/Application Support/Arc"),
            home.join("Library/Application Support/BraveSoftware/Brave-Browser"),
            home.join("Library/Application Support/Firefox"),
            home.join("Library/Application Support/Microsoft Edge"),
            home.join("Library/Safari"),
            home.join("Library/Cookies"),
            // Linux
            home.join(".config/google-chrome"),
            home.join(".config/chromium"),
            home.join(".config/BraveSoftware/Brave-Browser"),
            home.join(".mozilla/firefox"),
            home.join(".config/microsoft-edge"),
            // Windows
            home.join("AppData/Local/Google/Chrome/User Data"),
            home.join("AppData/Local/BraveSoftware/Brave-Browser/User Data"),
            home.join("AppData/Roaming/Mozilla/Firefox"),
            home.join("AppData/Local/Microsoft/Edge/User Data"),
        ]);
    }

    for p in &mut out {
        *p = canonicalize_path(p);
    }
    dedup_paths(&mut out);
    out
}

fn build_dev_caches(home: &Path, host_env: &[(String, String)]) -> Vec<PathBuf> {
    let cargo_home = host_env
        .iter()
        .find(|(k, _)| k == "CARGO_HOME")
        .map(|(_, v)| v.trim())
        .filter(|v| !v.is_empty())
        .map(|v| expand_tilde(v, home))
        .unwrap_or_else(|| home.join(".cargo"));

    let go_path = host_env
        .iter()
        .find(|(k, _)| k == "GOPATH")
        .map(|(_, v)| v.trim())
        .filter(|v| !v.is_empty())
        .map(|v| expand_tilde(v, home))
        .unwrap_or_else(|| home.join("go"));

    let mut caches = vec![
        cargo_home.join("registry"),
        cargo_home.join("git"),
        cargo_home.join(".package-cache"),
        home.join(".npm"),
        home.join(".pnpm-store"),
        home.join(".yarn"),
        home.join(".bun/install/cache"),
        go_path.join("pkg/mod"),
        home.join(".cache/pip"),
        home.join(".cache/uv"),
        home.join(".cache/go-build"),
        home.join(".cache/yarn"),
        home.join(".cache/ms-playwright"),
    ];
    for p in &mut caches {
        *p = canonicalize_path(p);
    }
    dedup_paths(&mut caches);
    caches
}

fn dedup_paths(paths: &mut Vec<PathBuf>) {
    let mut seen = HashSet::new();
    paths.retain(|p| seen.insert(p.clone()));
}
