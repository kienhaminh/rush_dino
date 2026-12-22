//! `git_remote` and `github`: git's network commands and the GitHub CLI, run by the server with
//! the operator's keys, for bots whose shells hold none (sandbox plan GĐ3). The server runs
//! them outside the sandbox, so each one is held to rules a bot cannot change: the repository
//! must be one the bot may write, its own git config may not name a program to run, hooks and
//! local transports are off, a push goes to a configured remote and never force-pushes the
//! default branch, and `github` runs only reading and pull-request work. Every call is in the
//! security log.
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;

use rushdino_common::{
    sandbox_grants::{self, GrantKind},
    security_log::{self, ActorKind, NewEvent},
    AppError, Result,
};

use crate::tool_contract::{ToolCategory, ToolContext, ToolMetadata, TypedTool};

/// Configuration every brokered command runs with, over anything a repository sets: no hooks,
/// no file-system monitor, no transport that runs a local program or reads a local path.
pub const SAFE_CONFIG: [(&str, &str); 5] = [
    ("core.hooksPath", "/dev/null"),
    ("core.fsmonitor", "false"),
    ("protocol.ext.allow", "never"),
    ("protocol.fd.allow", "never"),
    ("protocol.file.allow", "never"),
];

/// How long one brokered command may take.
const TIMEOUT: Duration = Duration::from_secs(300);
/// Characters of output a result keeps.
const OUTPUT_MAX_CHARS: usize = 20_000;
/// Branches never force-pushed, besides the remote's default branch.
const PROTECTED_BRANCHES: [&str; 6] = ["main", "master", "dev", "develop", "production", "release"];

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum GitRemoteAction {
    /// Push a branch to a configured remote.
    Push,
    /// Fetch from a configured remote.
    Fetch,
    /// Fetch and merge (or rebase, as the repository's `pull.rebase` says).
    Pull,
    /// Clone a repository into a new folder.
    Clone,
}

#[derive(Deserialize, JsonSchema)]
pub struct GitRemoteArgs {
    pub action: GitRemoteAction,
    /// The repository folder, relative to the workspace or absolute; the workspace when
    /// omitted. For `clone`, the folder to clone into (it must not exist yet).
    pub repo: Option<String>,
    /// A remote configured in the repository (`git remote`); `origin` when omitted.
    pub remote: Option<String>,
    /// The branch to push (the current one when omitted), or to fetch or pull.
    pub branch: Option<String>,
    /// For `clone`: the repository URL (`https://…`, `ssh://…` or `git@host:owner/repo.git`).
    pub url: Option<String>,
    /// For `push`: record the remote branch as the branch's upstream.
    #[serde(default)]
    pub set_upstream: bool,
    /// For `push`: replace the remote branch if it has not moved since the last fetch. Refused
    /// for the default and protected branches.
    #[serde(default)]
    pub force_with_lease: bool,
}

pub struct GitRemoteTool {
    home: PathBuf,
}

impl GitRemoteTool {
    pub fn new(home: PathBuf) -> Self {
        Self { home }
    }
}

#[async_trait]
impl TypedTool for GitRemoteTool {
    type Args = GitRemoteArgs;
    type Output = String;

    const SPEC: &'static crate::tool_catalog::ToolSpec = &crate::tool_catalog::GIT_REMOTE;

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin(Self::SPEC.name, ToolCategory::Runtime)
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        let workspace = ctx
            .workspace_override
            .clone()
            .unwrap_or_else(|| rushdino_common::init::work_dir(&self.home));
        let target = match args.repo.as_deref().map(str::trim) {
            Some(repo) if !repo.is_empty() => {
                let path = Path::new(repo);
                if path.is_absolute() {
                    path.to_path_buf()
                } else {
                    workspace.join(path)
                }
            }
            _ => workspace.clone(),
        };
        let target = rushdino_security::fence::real(&target).ok_or_else(|| {
            AppError::Validation(format!("`{}` is not a folder path", target.display()))
        })?;
        let fence = writable_fence(ctx, &workspace).await?;
        if !fence.allows_write(&target) {
            if ctx.is_workspace_fenced() {
                return Err(AppError::Validation(
                    "The repository is outside the pinned Space".into(),
                ));
            }
            return Err(AppError::Validation(format!(
                "{} is outside the folders this turn may write; ask to widen the sandbox with \
                 bash `widen` first",
                target.display()
            )));
        }
        let remote = args.remote.as_deref().unwrap_or("origin").trim().to_owned();
        let mut git = vec![];
        let cwd;
        match args.action {
            GitRemoteAction::Clone => {
                let url = args
                    .url
                    .as_deref()
                    .map(str::trim)
                    .filter(|url| !url.is_empty())
                    .ok_or_else(|| AppError::Validation("`clone` needs `url`".into()))?;
                check_url(url)?;
                check_host(ctx, url).await?;
                if target.exists() {
                    return Err(AppError::Validation(format!(
                        "{} already exists; name a new folder in `repo`",
                        target.display()
                    )));
                }
                cwd = target
                    .parent()
                    .filter(|parent| parent.is_dir())
                    .ok_or_else(|| {
                        AppError::Validation(format!(
                            "the folder above {} does not exist",
                            target.display()
                        ))
                    })?
                    .to_path_buf();
                git.extend(["clone".to_owned(), "--".to_owned(), url.to_owned()]);
                git.push(target.display().to_string());
            }
            action => {
                let top = repo_top(&target).await?;
                check_repo_scope(ctx, &fence, &top).await?;
                refuse_unsafe_config(&top).await?;
                check_remote(ctx, &top, &remote).await?;
                cwd = top.clone();
                match action {
                    GitRemoteAction::Push => {
                        let branch = match args.branch.as_deref().map(str::trim) {
                            Some(branch) if !branch.is_empty() => branch.to_owned(),
                            _ => current_branch(&top).await?,
                        };
                        check_branch(&branch)?;
                        git.push("push".to_owned());
                        if args.set_upstream {
                            git.push("--set-upstream".to_owned());
                        }
                        if args.force_with_lease {
                            let default = default_branch(&top, &remote).await;
                            if default.as_deref() == Some(branch.as_str())
                                || PROTECTED_BRANCHES.contains(&branch.as_str())
                            {
                                log(
                                    ctx,
                                    "git_push_refused",
                                    &top,
                                    &remote,
                                    &branch,
                                    "force to a protected branch",
                                )
                                .await;
                                return Err(AppError::Validation(format!(
                                    "`{branch}` is the default or a protected branch: it is never force-pushed"
                                )));
                            }
                            git.push("--force-with-lease".to_owned());
                        }
                        git.extend([
                            "--".to_owned(),
                            remote.clone(),
                            format!("{branch}:{branch}"),
                        ]);
                    }
                    GitRemoteAction::Fetch | GitRemoteAction::Pull => {
                        git.push(
                            if action == GitRemoteAction::Fetch {
                                "fetch"
                            } else {
                                "pull"
                            }
                            .to_owned(),
                        );
                        if action == GitRemoteAction::Pull {
                            git.push("--no-edit".to_owned());
                        }
                        git.extend(["--".to_owned(), remote.clone()]);
                        if let Some(branch) = args
                            .branch
                            .as_deref()
                            .map(str::trim)
                            .filter(|b| !b.is_empty())
                        {
                            check_branch(branch)?;
                            git.push(branch.to_owned());
                        }
                    }
                    GitRemoteAction::Clone => unreachable!("handled above"),
                }
            }
        }
        if args.action == GitRemoteAction::Pull {
            crate::checkpoint::before_tool_change(ctx, &cwd).await;
        }
        if ctx.is_workspace_fenced() {
            crate::mission_folders::ensure_live(ctx.mission_id.as_deref())?;
            check_repo_scope(ctx, &fence, &cwd).await?;
        }
        let output = run_brokered("git", &git, &cwd).await?;
        let branch = args.branch.clone().unwrap_or_default();
        log(
            ctx,
            "git_brokered",
            &target,
            &remote,
            &branch,
            &format!("{:?} {}", args.action, output.status),
        )
        .await;
        Ok(output.render())
    }
}

/// What a brokered command printed.
struct Brokered {
    status: String,
    stdout: String,
    stderr: String,
}

impl Brokered {
    fn render(&self) -> String {
        format!(
            "status: {}\nstdout:\n{}\nstderr:\n{}",
            self.status,
            crate::command_output::clip(&self.stdout, OUTPUT_MAX_CHARS),
            crate::command_output::clip(&self.stderr, OUTPUT_MAX_CHARS),
        )
    }
}

/// Runs `program args` in `cwd` with the operator's environment (their keys and agents), the
/// API secret removed, prompts off and [`SAFE_CONFIG`] over every git config, including the
/// git that `gh` starts.
async fn run_brokered(program: &str, args: &[String], cwd: &Path) -> Result<Brokered> {
    let mut command = tokio::process::Command::new(program);
    command
        .args(args)
        .current_dir(cwd)
        .env_remove(rushdino_common::config::API_SECRET_ENV)
        .env("PATH", crate::shell_runner::shell_path())
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GCM_INTERACTIVE", "never")
        .env("GH_PROMPT_DISABLED", "1")
        .env("GIT_CONFIG_COUNT", SAFE_CONFIG.len().to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    for (index, (key, value)) in SAFE_CONFIG.iter().enumerate() {
        command
            .env(format!("GIT_CONFIG_KEY_{index}"), key)
            .env(format!("GIT_CONFIG_VALUE_{index}"), value);
    }
    let output = tokio::time::timeout(TIMEOUT, command.output())
        .await
        .map_err(|_| AppError::Agent(format!("{program} timed out")))?
        .map_err(|error| AppError::Agent(format!("{program} could not start: {error}")))?;
    Ok(Brokered {
        status: output.status.to_string(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

/// A quick local git query (no network, no keys) under [`SAFE_CONFIG`].
async fn git_query(cwd: &Path, args: &[&str]) -> Result<String> {
    let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
    let output = run_brokered("git", &args, cwd).await?;
    if output.status != "exit status: 0" {
        return Err(AppError::Validation(format!(
            "git {} failed in {}: {}",
            args.join(" "),
            cwd.display(),
            output.stderr.trim()
        )));
    }
    Ok(output.stdout.trim().to_owned())
}

/// The fence of the folders `ctx`'s bot may write (`crate::sandbox::fence_for`).
async fn writable_fence(
    ctx: &ToolContext,
    workspace: &Path,
) -> Result<rushdino_security::fence::Fence> {
    if ctx.is_workspace_fenced() {
        crate::mission_folders::ensure_live(ctx.mission_id.as_deref())?;
        if ctx.workspace_override.is_none() || workspace.canonicalize()? != workspace {
            return Err(AppError::Validation(
                "The pinned Space folder is unavailable".into(),
            ));
        }
        // A bot's general grants and tool caches never authorize a different repository
        // during a pinned mission.
        return Ok(rushdino_security::fence::Fence {
            writable: vec![workspace.to_owned()],
            proxied_network: false,
        });
    }
    let workspace = workspace
        .canonicalize()
        .unwrap_or_else(|_| workspace.to_path_buf());
    let granted = match ctx.run_pool.as_deref() {
        Some(pool) => sandbox_grants::values(pool, ctx.actor_or_main(), GrantKind::Path).await?,
        None => Vec::new(),
    };
    let granted: Vec<PathBuf> = granted.into_iter().map(PathBuf::from).collect();
    let user_home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .and_then(|home| home.canonicalize().ok());
    Ok(crate::sandbox::fence_for(
        &workspace,
        &granted,
        user_home.as_deref(),
        false,
    ))
}

async fn check_repo_scope(
    ctx: &ToolContext,
    fence: &rushdino_security::fence::Fence,
    top: &Path,
) -> Result<()> {
    if !ctx.is_workspace_fenced() {
        return Ok(());
    }
    if !fence.allows_write(top) {
        return Err(AppError::Validation(
            "The repository root is outside the pinned Space".into(),
        ));
    }
    for flag in ["--git-dir", "--git-common-dir"] {
        let raw = git_query(top, &["rev-parse", "--path-format=absolute", flag]).await?;
        let canonical = Path::new(&raw).canonicalize().map_err(|_| {
            AppError::Validation(
                "The repository metadata directory is unavailable or outside the pinned Space"
                    .into(),
            )
        })?;
        if !fence.allows_write(&canonical) {
            return Err(AppError::Validation(
                "The repository metadata directory is outside the pinned Space".into(),
            ));
        }
    }
    Ok(())
}

pub(crate) async fn repo_top(path: &Path) -> Result<PathBuf> {
    let top = git_query(path, &["rev-parse", "--show-toplevel"]).await?;
    Ok(PathBuf::from(top))
}

async fn current_branch(top: &Path) -> Result<String> {
    git_query(top, &["symbolic-ref", "--short", "HEAD"])
        .await
        .map_err(|_| AppError::Validation("HEAD is not on a branch; name `branch`".into()))
}

/// The remote's default branch as last fetched (`origin/HEAD`).
async fn default_branch(top: &Path, remote: &str) -> Option<String> {
    let head = format!("refs/remotes/{remote}/HEAD");
    let full = git_query(top, &["symbolic-ref", "--short", &head])
        .await
        .ok()?;
    full.strip_prefix(&format!("{remote}/")).map(str::to_owned)
}

/// A branch name, not an option, a refspec or a deletion.
fn check_branch(branch: &str) -> Result<()> {
    if branch.is_empty()
        || branch.starts_with(['-', '+', ':'])
        || branch.contains([':', ' ', '\\', '~', '^', '?', '*', '['])
        || branch.contains("..")
    {
        return Err(AppError::Validation(format!(
            "`{branch}` is not a plain branch name"
        )));
    }
    Ok(())
}

/// `remote` is configured in the repository and points at a network URL on a host the bot may
/// reach.
async fn check_remote(ctx: &ToolContext, top: &Path, remote: &str) -> Result<()> {
    let remotes = git_query(top, &["remote"]).await?;
    if !remotes.lines().any(|line| line.trim() == remote) {
        return Err(AppError::Validation(format!(
            "`{remote}` is not a remote of this repository (it has: {})",
            remotes.lines().collect::<Vec<_>>().join(", ")
        )));
    }
    for which in [
        &["remote", "get-url", remote][..],
        &["remote", "get-url", "--push", remote],
    ] {
        let url = git_query(top, which).await?;
        check_url(&url)?;
        check_host(ctx, &url).await?;
    }
    Ok(())
}

/// The URL's host is one the bot's own commands could reach through the egress proxy: a known
/// coding host or one granted to the bot, never a denylisted name or a private address. The
/// broker runs outside the proxy, so it applies the proxy's rule itself.
async fn check_host(ctx: &ToolContext, url: &str) -> Result<()> {
    let host = crate::sandbox::normalize_host(url).map_err(AppError::Validation)?;
    if rushdino_security::egress_hosts::denylisted(&host) {
        return Err(AppError::Validation(format!(
            "{host} is on the denylist; git does not reach it for bots"
        )));
    }
    let granted = match ctx.run_pool.as_deref() {
        Some(pool) => sandbox_grants::host_grant(pool, ctx.actor_or_main(), &host)
            .await?
            .is_some(),
        None => false,
    };
    if !granted && !rushdino_security::egress_hosts::known(&host) {
        return Err(AppError::Validation(format!(
            "{host} is not a host this bot may reach yet; ask for it with bash `widen` \
             (`hosts: [\"{host}\"]`) first"
        )));
    }
    if let Ok(addresses) = tokio::net::lookup_host((host.as_str(), 443)).await {
        if addresses
            .map(|address| address.ip())
            .any(rushdino_security::validation::is_private_ip)
        {
            return Err(AppError::Validation(format!(
                "{host} resolves to a private address, which stays blocked"
            )));
        }
    }
    Ok(())
}

/// A network URL: `https://`, `http://`, `ssh://`, `git://` or `user@host:path`.
fn check_url(url: &str) -> Result<()> {
    let lower = url.to_ascii_lowercase();
    let network = ["https://", "http://", "ssh://", "git://"]
        .iter()
        .any(|scheme| lower.starts_with(scheme))
        || scp_like(url);
    if !network || url.starts_with('-') {
        return Err(AppError::Validation(format!(
            "`{url}` is not a network git URL; only https, ssh and git remotes are reached"
        )));
    }
    Ok(())
}

/// `user@host:path`, git's short form for SSH.
fn scp_like(url: &str) -> bool {
    let Some((user_host, path)) = url.split_once(':') else {
        return false;
    };
    !path.starts_with("//")
        && user_host.contains('@')
        && !user_host.contains('/')
        && !path.is_empty()
}

/// Keys of a repository's own config that would make git run a program, read a file as config
/// or send its requests elsewhere. A brokered command runs outside the sandbox with the
/// operator's keys, and a bot may write its repository's config, so they are refused.
fn unsafe_local_key(key: &str, value: &str) -> bool {
    let key = key.to_ascii_lowercase();
    let section_end = |section: &str, last: &[&str]| {
        key.starts_with(&format!("{section}."))
            && last.iter().any(|name| key.ends_with(&format!(".{name}")))
    };
    // Git LFS sets its own filters in the repositories that use it.
    if (key.starts_with("filter.lfs.")
        && matches!(
            value.trim(),
            "git-lfs clean -- %f" | "git-lfs smudge -- %f" | "git-lfs filter-process"
        ))
        || (key == "filter.lfs.required" && matches!(value.trim(), "true" | "false"))
    {
        return false;
    }
    matches!(
        key.as_str(),
        "core.sshcommand"
            | "core.gitproxy"
            | "core.askpass"
            | "core.pager"
            | "core.editor"
            | "sequence.editor"
            | "diff.external"
            | "gpg.program"
            | "uploadpack.packobjectshook"
            | "include.path"
            | "http.proxy"
            | "http.extraheader"
            | "http.cookiefile"
    ) || key.starts_with("credential.") && key.ends_with("helper")
        || key.starts_with("includeif.")
        || key.starts_with("url.")
        || key.starts_with("protocol.")
        || key.starts_with("filter.")
        || key.starts_with("mergetool.")
        || key.starts_with("difftool.")
        || key.starts_with("pager.")
        || key.starts_with("http.ssl")
        || section_end("http", &["proxy", "extraheader", "cookiefile"])
        || (key.starts_with("http.")
            && key
                .rsplit('.')
                .next()
                .is_some_and(|last| last.starts_with("ssl")))
        || section_end("remote", &["receivepack", "uploadpack", "vcs", "proxy"])
        || section_end("diff", &["textconv", "command"])
        || section_end("merge", &["driver"])
        || section_end("gpg", &["program"])
        || section_end("submodule", &["update"]) && value.trim_start().starts_with('!')
}

/// Refuses a repository whose own config (local or per-worktree) holds an [`unsafe_local_key`].
pub(crate) async fn refuse_unsafe_config(top: &Path) -> Result<()> {
    let listed = git_query(top, &["config", "--list", "--show-scope"]).await?;
    let mut found = Vec::new();
    for line in listed.lines() {
        let Some((scope, entry)) = line.split_once('\t') else {
            continue;
        };
        if scope != "local" && scope != "worktree" {
            continue;
        }
        let (key, value) = entry.split_once('=').unwrap_or((entry, ""));
        if unsafe_local_key(key, value) && !found.contains(&key.to_owned()) {
            found.push(key.to_owned());
        }
    }
    if found.is_empty() {
        return Ok(());
    }
    Err(AppError::Validation(format!(
        "this repository's own git config sets {}, which could run a program with the \
         operator's keys; the server does not run git here until the operator removes it",
        found.join(", ")
    )))
}

async fn log(ctx: &ToolContext, kind: &str, repo: &Path, remote: &str, branch: &str, what: &str) {
    let Some(pool) = ctx.run_pool.as_deref() else {
        return;
    };
    security_log::record_or_warn(
        pool,
        NewEvent {
            actor_kind: ActorKind::Bot,
            actor_id: ctx.actor_or_main().to_owned(),
            kind: kind.to_owned(),
            subject: repo.display().to_string(),
            detail: serde_json::json!({ "remote": remote, "branch": branch, "what": what }),
        },
    )
    .await;
}

#[derive(Deserialize, JsonSchema)]
pub struct GithubArgs {
    /// The `gh` arguments, without `gh` (`["pr", "create", "--fill"]`).
    pub args: Vec<String>,
    /// The repository folder to run in, relative to the workspace or absolute; the workspace
    /// when omitted.
    pub repo: Option<String>,
}

pub struct GithubTool {
    home: PathBuf,
}

impl GithubTool {
    pub fn new(home: PathBuf) -> Self {
        Self { home }
    }
}

/// `gh` commands the server runs for bots: reading, and pull request, issue and workflow run
/// work. Anything that changes keys, secrets, settings or repositories themselves is refused.
const GITHUB_ALLOWED: &[(&str, &[&str])] = &[
    (
        "pr",
        &[
            "create", "view", "list", "status", "checks", "diff", "comment", "edit", "ready",
            "review", "merge", "close", "reopen", "checkout",
        ],
    ),
    (
        "issue",
        &[
            "create", "view", "list", "status", "comment", "edit", "close", "reopen",
        ],
    ),
    ("run", &["list", "view", "watch", "rerun", "download"]),
    ("workflow", &["list", "view"]),
    ("repo", &["view"]),
    ("release", &["list", "view"]),
    ("label", &["list"]),
    ("search", &["repos", "issues", "prs", "code", "commits"]),
];

/// `gh` options that read or write a local file. The broker runs `gh` outside the sandbox, so a
/// path there could read a closed credential store into a comment or write outside the fence.
const GITHUB_FILE_OPTIONS: [&str; 5] = ["-F", "--body-file", "-D", "--dir", "--input"];

/// Why `args` may not run through the broker, if it may not.
pub fn refuse_github(args: &[String]) -> Option<String> {
    let file_option = args.iter().find(|arg| {
        let short_cluster = !arg.starts_with("--")
            && arg
                .strip_prefix('-')
                .is_some_and(|flags| flags.contains(['F', 'D']));
        short_cluster
            || GITHUB_FILE_OPTIONS
                .iter()
                .any(|option| arg.as_str() == *option || arg.starts_with(&format!("{option}=")))
    });
    if let Some(option) = file_option {
        return Some(format!(
            "`{option}` reads or writes a local file, which the broker does not do for bots; \
             pass the text itself (`--body`) or run the download in the workspace"
        ));
    }
    if args.iter().any(|arg| arg == "--admin") {
        return Some(
            "`--admin` bypasses the repository's branch protection; it is not run for bots".into(),
        );
    }
    let first = args.first().map(String::as_str).unwrap_or_default();
    if first == "api" {
        let writes = args.iter().any(|arg| {
            let arg = arg.as_str();
            matches!(arg, "-f" | "--field" | "--raw-field")
                || arg.starts_with("--field=")
                || arg.starts_with("--raw-field=")
        });
        let method = args.iter().enumerate().find_map(|(index, arg)| {
            if arg == "-X" || arg == "--method" {
                args.get(index + 1).cloned()
            } else {
                arg.strip_prefix("--method=")
                    .or_else(|| arg.strip_prefix("-X"))
                    .filter(|method| !method.is_empty())
                    .map(str::to_owned)
            }
        });
        if writes || method.is_some_and(|method| !method.eq_ignore_ascii_case("GET")) {
            return Some("`gh api` runs only GET requests here".into());
        }
        return None;
    }
    let second = args.get(1).map(String::as_str).unwrap_or_default();
    let allowed = GITHUB_ALLOWED
        .iter()
        .any(|(group, actions)| *group == first && actions.contains(&second));
    if allowed {
        return None;
    }
    Some(format!(
        "`gh {first} {second}` is not run for bots; the server runs pull request, issue and \
         run commands, `repo view`, `release list|view`, searches and GET `gh api` calls"
    ))
}

#[async_trait]
impl TypedTool for GithubTool {
    type Args = GithubArgs;
    type Output = String;

    const SPEC: &'static crate::tool_catalog::ToolSpec = &crate::tool_catalog::GITHUB;

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin(Self::SPEC.name, ToolCategory::Runtime)
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        if let Some(why) = refuse_github(&args.args) {
            return Err(AppError::Validation(why));
        }
        let workspace = ctx
            .workspace_override
            .clone()
            .unwrap_or_else(|| rushdino_common::init::work_dir(&self.home));
        let folder = match args.repo.as_deref().map(str::trim) {
            Some(repo) if !repo.is_empty() => {
                let path = Path::new(repo);
                if path.is_absolute() {
                    path.to_path_buf()
                } else {
                    workspace.join(path)
                }
            }
            _ => workspace.clone(),
        };
        let folder = folder
            .canonicalize()
            .map_err(|error| AppError::Validation(format!("{}: {error}", folder.display())))?;
        let fence = writable_fence(ctx, &workspace).await?;
        if !fence.allows_write(&folder) {
            return Err(AppError::Validation(format!(
                "{} is outside the folders this turn may write",
                folder.display()
            )));
        }
        // `gh` starts git in the repository it runs in.
        if let Ok(top) = repo_top(&folder).await {
            check_repo_scope(ctx, &fence, &top).await?;
            refuse_unsafe_config(&top).await?;
        }
        let output = run_brokered("gh", &args.args, &folder).await?;
        log(
            ctx,
            "github_brokered",
            &folder,
            "",
            "",
            &format!("gh {} ({})", args.args.join(" "), output.status),
        )
        .await;
        Ok(output.render())
    }
}

#[cfg(test)]
#[path = "git_remote_tests.rs"]
mod tests;
