//! Single facade (`Sandbox` + `TurnSandbox`) coordinating policy, env scrubbing, egress proxy,
//! OS kernel confinement, git checkpoints, and SQLite persistence.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
    time::Duration,
};

use rushdino_common::{AppConfig, AppError, Result, config::SandboxSection};
use sqlx::SqlitePool;

use super::{
    checkpoint::{CheckpointManager, RestoreResult},
    env::{apply_proxy_env, scrub_env},
    os::{OsSandbox, ShellExecRequest},
    policy::{AccessDecision, SandboxPolicy, TurnGrants},
    proxy::{EgressProxy, ProxyScope},
    store::{
        GrantKind, NewGrant, NewPending, PendingDecision, ResolvedPending, SandboxCheckpoint,
        SandboxGrant, SandboxPending, SandboxStore,
    },
    zones::{canonicalize_path, extract_operator_hosts, extract_operator_paths},
};

/// Configuration inputs used to construct a `Sandbox`.
#[derive(Debug, Clone)]
pub struct SandboxConfig {
    pub home_dir: PathBuf,
    pub rushdino_home: PathBuf,
    pub work_dir: PathBuf,
    pub temp_dirs: Vec<PathBuf>,
    pub host_env: Vec<(String, String)>,
    pub section: SandboxSection,
}

impl SandboxConfig {
    /// Constructs production sandbox settings from `AppConfig`, `work_dir`, and current host env
    /// (captured BEFORE any env scrubbing).
    pub fn from_app_config(config: &AppConfig, work_dir: impl Into<PathBuf>) -> Self {
        let host_env: Vec<(String, String)> = std::env::vars().collect();
        let home_dir = detect_home_dir(&host_env);
        let temp_dirs = default_temp_dirs(&host_env);
        Self {
            home_dir,
            rushdino_home: config.data_dir.clone(),
            work_dir: work_dir.into(),
            temp_dirs,
            host_env,
            section: config.sandbox.clone(),
        }
    }

    pub fn with_home_dir(mut self, home_dir: impl Into<PathBuf>) -> Self {
        self.home_dir = home_dir.into();
        self
    }

    pub fn with_temp_dirs(mut self, temp_dirs: Vec<PathBuf>) -> Self {
        self.temp_dirs = temp_dirs;
        self
    }

    pub fn with_host_env(mut self, host_env: Vec<(String, String)>) -> Self {
        self.host_env = host_env;
        self
    }

    pub fn with_section(mut self, section: SandboxSection) -> Self {
        self.section = section;
        self
    }
}

/// Request describing one bot turn for `Sandbox::for_turn`.
#[derive(Debug, Clone)]
pub struct TurnSandboxRequest {
    pub run_id: String,
    pub bot_id: String,
    pub conversation_id: String,
    /// Authenticated Operator direct-chat message for implicit turn grants (ignored when `strict_background` is true).
    pub operator_text: Option<String>,
    /// True for routines, background tasks, dreaming, or peer handoffs (disables implicit turn grants).
    pub strict_background: bool,
}

/// Structured result of running a shell command inside `TurnSandbox::run_shell`.
#[derive(Debug, Clone)]
pub struct ShellOutcome {
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stdout_truncated: bool,
    pub stderr: String,
    pub stderr_truncated: bool,
    pub timed_out: bool,
    pub blocked_hosts: Vec<String>,
    pub blocked_path_hint: Option<String>,
    pub confined: bool,
}

#[derive(Debug, Clone)]
struct OneShotGrant {
    conversation_id: String,
    kind: GrantKind,
    value: String,
}

struct SandboxInner {
    store: SandboxStore,
    checkpoints: CheckpointManager,
    proxy: EgressProxy,
    policy: SandboxPolicy,
    host_env: Vec<(String, String)>,
    one_shot_grants: RwLock<HashMap<String, Vec<OneShotGrant>>>,
}

/// Cloneable runtime facade for the 3-Zone Machine-Wide Sandbox (held in `AppState`).
#[derive(Clone)]
pub struct Sandbox {
    inner: Arc<SandboxInner>,
}

impl Sandbox {
    /// Initializes the sandbox engine, runs SQLite migrations, and compiles the 3-layer policy.
    pub async fn new(pool: SqlitePool, config: SandboxConfig) -> Result<Self> {
        let store = SandboxStore::from_pool(pool).await?;
        let policy = SandboxPolicy::compile(
            &config.home_dir,
            &config.rushdino_home,
            &config.work_dir,
            &config.temp_dirs,
            &config.host_env,
            &config.section,
        );
        let checkpoints = CheckpointManager::new(store.clone());
        Ok(Self {
            inner: Arc::new(SandboxInner {
                store,
                checkpoints,
                proxy: EgressProxy::new(),
                policy,
                host_env: config.host_env,
                one_shot_grants: RwLock::new(HashMap::new()),
            }),
        })
    }

    pub fn store(&self) -> &SandboxStore {
        &self.inner.store
    }

    pub fn policy(&self) -> &SandboxPolicy {
        &self.inner.policy
    }

    pub fn checkpoints(&self) -> &CheckpointManager {
        &self.inner.checkpoints
    }

    pub fn proxy(&self) -> &EgressProxy {
        &self.inner.proxy
    }

    /// Creates a turn-scoped sandbox combining persisted grants, any consumed one-shot grants,
    /// and (when not `strict_background`) implicit turn grants from the Operator's message.
    pub async fn for_turn(&self, req: TurnSandboxRequest) -> Result<TurnSandbox> {
        let persisted = self.inner.store.list_grants(Some(&req.bot_id)).await?;
        let one_shots = if req.strict_background {
            Vec::new()
        } else {
            self.take_one_shot_grants(&req.bot_id, &req.conversation_id)
        };

        let mut write_paths = Vec::new();
        let mut allow_hosts = Vec::new();

        for grant in persisted {
            match grant.kind {
                GrantKind::Path => write_paths.push(canonicalize_path(Path::new(&grant.value))),
                GrantKind::Host => allow_hosts.push(grant.value),
            }
        }
        for grant in one_shots {
            match grant.kind {
                GrantKind::Path => write_paths.push(canonicalize_path(Path::new(&grant.value))),
                GrantKind::Host => allow_hosts.push(grant.value),
            }
        }

        let (implicit_paths, implicit_hosts) = if req.strict_background {
            (Vec::new(), Vec::new())
        } else if let Some(text) = req.operator_text.as_deref() {
            let paths =
                extract_operator_paths(text, self.inner.policy.home_dir(), &self.inner.policy);
            let hosts = extract_operator_hosts(text);
            (paths, hosts)
        } else {
            (Vec::new(), Vec::new())
        };

        write_paths.extend(implicit_paths.iter().cloned());
        allow_hosts.extend(implicit_hosts.iter().cloned());

        Ok(TurnSandbox {
            sandbox: self.clone(),
            run_id: req.run_id,
            bot_id: req.bot_id,
            conversation_id: req.conversation_id,
            grants: TurnGrants {
                write_paths,
                allow_hosts,
            },
            implicit_paths,
            implicit_hosts,
        })
    }

    pub async fn list_grants(&self, bot_id: Option<&str>) -> Result<Vec<SandboxGrant>> {
        self.inner.store.list_grants(bot_id).await
    }

    pub async fn add_grant(&self, grant: NewGrant) -> Result<SandboxGrant> {
        self.inner
            .store
            .upsert_grant(grant, &self.inner.policy)
            .await
    }

    pub async fn remove_grant(&self, bot_id: &str, kind: GrantKind, value: &str) -> Result<bool> {
        self.inner.store.delete_grant(bot_id, kind, value).await
    }

    pub async fn list_checkpoints(&self, limit: usize) -> Result<Vec<SandboxCheckpoint>> {
        self.inner.store.list_checkpoints(limit).await
    }

    pub async fn restore_checkpoint(&self, checkpoint_id: &str) -> Result<RestoreResult> {
        self.inner.checkpoints.restore(checkpoint_id).await
    }

    pub async fn list_pending(&self, bot_id: Option<&str>) -> Result<Vec<SandboxPending>> {
        self.inner.store.list_pending(bot_id).await
    }

    /// Resolves a pending request (`once`, `always`, or `deny`).
    /// For `once`, registers a one-shot grant consumed by the bot's next turn.
    pub async fn resolve_pending(
        &self,
        id: &str,
        decision: PendingDecision,
    ) -> Result<ResolvedPending> {
        let (resolved, conversation_id) = self
            .inner
            .store
            .resolve_pending_with_conversation(id, decision, &self.inner.policy)
            .await?;

        if decision == PendingDecision::Once {
            let mut guard = match self.inner.one_shot_grants.write() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            guard
                .entry(resolved.bot_id.clone())
                .or_default()
                .push(OneShotGrant {
                    conversation_id,
                    kind: resolved.kind,
                    value: resolved.value.clone(),
                });
        }

        Ok(resolved)
    }

    fn take_one_shot_grants(&self, bot_id: &str, conversation_id: &str) -> Vec<OneShotGrant> {
        let mut guard = match self.inner.one_shot_grants.write() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        let Some(entries) = guard.get_mut(bot_id) else {
            return Vec::new();
        };
        let mut matched = Vec::new();
        let mut remaining = Vec::new();
        for entry in std::mem::take(entries) {
            if entry.conversation_id == conversation_id {
                matched.push(entry);
            } else {
                remaining.push(entry);
            }
        }
        if remaining.is_empty() {
            guard.remove(bot_id);
        } else {
            *entries = remaining;
        }
        matched
    }
}

/// Per-turn sandbox handle passed to bot tools (`read_file`, `write_file`, `bash`, `web_fetch`).
#[derive(Clone)]
pub struct TurnSandbox {
    sandbox: Sandbox,
    run_id: String,
    bot_id: String,
    conversation_id: String,
    grants: TurnGrants,
    implicit_paths: Vec<PathBuf>,
    implicit_hosts: Vec<String>,
}

impl TurnSandbox {
    pub fn run_id(&self) -> &str {
        &self.run_id
    }

    pub fn bot_id(&self) -> &str {
        &self.bot_id
    }

    pub fn conversation_id(&self) -> &str {
        &self.conversation_id
    }

    pub fn implicit_paths(&self) -> &[PathBuf] {
        &self.implicit_paths
    }

    pub fn implicit_hosts(&self) -> &[String] {
        &self.implicit_hosts
    }

    pub fn check_read(&self, path: &Path) -> AccessDecision {
        self.sandbox.inner.policy.check_read(path)
    }

    pub fn check_write(&self, path: &Path) -> AccessDecision {
        self.sandbox
            .inner
            .policy
            .check_write_with_grants(path, &self.grants)
    }

    pub fn check_host(&self, host: &str) -> AccessDecision {
        self.sandbox
            .inner
            .policy
            .check_host_with_grants(host, &self.grants)
    }

    pub async fn snapshot_before_write(&self, path: &Path) -> Result<Option<SandboxCheckpoint>> {
        self.sandbox
            .inner
            .checkpoints
            .snapshot_if_needed(&self.run_id, &self.bot_id, path)
            .await
    }

    pub async fn record_pending(
        &self,
        kind: GrantKind,
        value: &str,
        reason: &str,
    ) -> Result<SandboxPending> {
        self.sandbox
            .inner
            .store
            .record_pending(
                NewPending {
                    bot_id: self.bot_id.clone(),
                    conversation_id: self.conversation_id.clone(),
                    kind,
                    value: value.to_owned(),
                    reason: reason.to_owned(),
                },
                &self.sandbox.inner.policy,
            )
            .await
    }

    /// Executes a shell command under OS kernel confinement + scrubbed env + per-turn `EgressProxy`.
    /// Records `sandbox_pending` entries for any Net Zone 2 public hosts blocked by the proxy.
    pub async fn run_shell(
        &self,
        command: &str,
        cwd: Option<&Path>,
        timeout: Duration,
        max_output_bytes: usize,
    ) -> Result<ShellOutcome> {
        let effective_cwd = match cwd {
            Some(dir) => {
                let canon = canonicalize_path(dir);
                if !canon.is_dir() {
                    return Err(AppError::Validation(format!(
                        "cwd '{}' is not a directory",
                        dir.display()
                    )));
                }
                if let AccessDecision::Deny { reason, .. } = self.check_read(&canon) {
                    return Err(AppError::forbidden("sandbox_cwd_denied", reason));
                }
                canon
            }
            None => self.sandbox.inner.policy.work_dir().to_path_buf(),
        };

        // Snapshot git repo if the working directory is inside one before running shell commands.
        let _ = self.snapshot_before_write(&effective_cwd).await;

        let allow_hosts = self
            .sandbox
            .inner
            .policy
            .effective_allow_hosts(&self.grants);
        let turn_proxy = self
            .sandbox
            .inner
            .proxy
            .bind_scope(ProxyScope::new(allow_hosts))
            .await?;

        let mut env = scrub_env(
            &self.sandbox.inner.host_env,
            Some(&self.sandbox.inner.policy),
        );
        apply_proxy_env(&mut env, turn_proxy.port());

        let policy_spec = self.sandbox.inner.policy.os_spec(&self.grants);
        let raw = OsSandbox::execute(ShellExecRequest {
            command: command.to_owned(),
            cwd: effective_cwd,
            env,
            proxy_port: turn_proxy.port(),
            policy_spec,
            timeout,
            max_output_bytes,
        })
        .await?;

        let blocked_hosts = turn_proxy.blocked_hosts();
        for host in &blocked_hosts {
            let _ = self
                .record_pending(
                    GrantKind::Host,
                    host,
                    &format!("shell command attempted outbound connection to '{host}'"),
                )
                .await;
        }

        let blocked_path_hint = if raw.exit_code != Some(0) {
            extract_blocked_path_hint(&raw.stderr)
        } else {
            None
        };

        Ok(ShellOutcome {
            exit_code: raw.exit_code,
            stdout: raw.stdout,
            stdout_truncated: raw.stdout_truncated,
            stderr: raw.stderr,
            stderr_truncated: raw.stderr_truncated,
            timed_out: raw.timed_out,
            blocked_hosts,
            blocked_path_hint,
            confined: raw.confined,
        })
    }
}

fn detect_home_dir(host_env: &[(String, String)]) -> PathBuf {
    for key in ["HOME", "USERPROFILE"] {
        if let Some((_, val)) = host_env.iter().find(|(k, _)| k == key) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed);
            }
        }
    }
    PathBuf::from(".")
}

fn default_temp_dirs(host_env: &[(String, String)]) -> Vec<PathBuf> {
    let mut dirs = vec![
        PathBuf::from("/tmp"),
        PathBuf::from("/private/tmp"),
        PathBuf::from("/var/tmp"),
        PathBuf::from("/private/var/tmp"),
        std::env::temp_dir(),
    ];
    for key in ["TMPDIR", "TEMP", "TMP"] {
        if let Some((_, val)) = host_env.iter().find(|(k, _)| k == key) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                dirs.push(PathBuf::from(trimmed));
            }
        }
    }
    dirs
}

fn extract_blocked_path_hint(stderr: &str) -> Option<String> {
    for line in stderr.lines() {
        if !(line.contains("Operation not permitted") || line.contains("Permission denied")) {
            continue;
        }
        for token in line.split_whitespace() {
            let clean = token.trim_matches(|c: char| matches!(c, ':' | '\'' | '"' | '`' | ';'));
            if clean.starts_with('/') && clean.len() > 1 {
                return Some(clean.to_owned());
            }
        }
    }
    None
}
