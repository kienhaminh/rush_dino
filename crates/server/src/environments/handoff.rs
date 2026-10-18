//! Handing an environment back (design §8): a draft pull request from its branch, a merge into
//! its base branch in the project folder, or discarding it. Only the operator's
//! `POST /api/environments/:id/handoff` reaches this; no command exposes it to agents, and the
//! kill switch does not stop it. Git and `gh` run as the server, outside any fence, with the
//! operator's credentials, so their hooks run unfenced too.
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use serde::Serialize;
use tokio::process::Command;

use rushdino_common::{error::RefusalKind, AppError, Result};

use super::{git, store, EnvironmentRecord, EnvironmentService, EnvironmentState};

#[cfg(test)]
#[path = "handoff_tests.rs"]
mod tests;

/// How long a handed-off or discarded environment's row stays before the collector removes it.
const TRACE_TTL: Duration = Duration::from_secs(30 * 24 * 3600);
const REMOTE: &str = "origin";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandoffAction {
    PullRequest,
    Merge,
    /// `delete_branch` deletes the branch only when it is merged (`git branch -d`).
    Discard {
        delete_branch: bool,
    },
}

impl HandoffAction {
    fn as_str(self) -> &'static str {
        match self {
            Self::PullRequest => "pull_request",
            Self::Merge => "merge",
            Self::Discard { .. } => "discard",
        }
    }
}

/// What the operator should know before choosing a handoff.
#[derive(Debug, Clone, Serialize)]
pub struct Preflight {
    pub base_ref: Option<String>,
    /// The branch the project folder has checked out; a merge needs it to be `base_ref`.
    pub checkout_branch: Option<String>,
    pub checkout_dirty: bool,
    /// Uncommitted changes in the worktree, which a merge would not carry and discard loses.
    pub worktree_dirty: bool,
    /// Commits landed after the services started, so the prototype shows an older candidate.
    pub stale: bool,
    pub branch_merged: bool,
    pub remote_url: Option<String>,
    /// `missing`, `signed_out` or `ready`.
    pub gh: &'static str,
    pub pr_url: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct HandoffOutcome {
    pub action: &'static str,
    pub pr_url: Option<String>,
    /// Where to open a pull request by hand when `gh` is not installed.
    pub compare_url: Option<String>,
    /// False when an earlier handoff already produced this result.
    pub changed: bool,
}

fn refused(code: &'static str, message: impl Into<String>) -> AppError {
    AppError::Refused {
        kind: RefusalKind::Conflict,
        code,
        message: message.into(),
    }
}

/// Accepts only an `https` pull request URL.
pub(crate) fn checked_pr_url(text: &str) -> Result<String> {
    let url = url::Url::parse(text.trim())
        .map_err(|_| AppError::Validation(format!("{text:?} is not a URL")))?;
    if url.scheme() != "https" || url.host_str().is_none() {
        return Err(AppError::Validation(
            "a pull request URL must be https".into(),
        ));
    }
    Ok(url.to_string())
}

/// The GitHub compare page for `branch` against `base`, from an https or SSH remote URL.
pub(crate) fn compare_url(remote: &str, base: &str, branch: &str) -> Option<String> {
    let path = remote
        .strip_prefix("https://github.com/")
        .or_else(|| remote.strip_prefix("git@github.com:"))
        .or_else(|| remote.strip_prefix("ssh://git@github.com/"))?;
    let path = path.trim_end_matches('/').trim_end_matches(".git");
    if path.split('/').count() != 2 {
        return None;
    }
    Some(format!(
        "https://github.com/{path}/compare/{base}...{branch}?expand=1"
    ))
}

/// The branch a pull request targets: a remote-tracking `origin/x` names `x`.
fn pr_base(base: &str) -> &str {
    base.strip_prefix("origin/").unwrap_or(base)
}

fn find_gh(override_path: Option<&PathBuf>) -> Option<PathBuf> {
    if let Some(path) = override_path {
        return Some(path.clone());
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .chain(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from))
        .map(|dir| dir.join("gh"))
        .find(|candidate| candidate.is_file())
}

async fn gh(bin: &Path, dir: &Path, args: &[&str]) -> Result<String> {
    let output = Command::new(bin)
        .args(args)
        .current_dir(dir)
        .env("GH_PROMPT_DISABLED", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(std::process::Stdio::null())
        .output()
        .await
        .map_err(|error| AppError::Agent(format!("cannot run gh: {error}")))?;
    if !output.status.success() {
        return Err(AppError::Validation(format!(
            "gh {} failed: {}",
            args.iter().take(2).copied().collect::<Vec<_>>().join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

async fn gh_ready(bin: &Path, dir: &Path) -> bool {
    gh(bin, dir, &["auth", "status"]).await.is_ok()
}

/// A pull request already open (or closed) from `branch`, newest first.
async fn existing_pr(bin: &Path, dir: &Path, branch: &str) -> Result<Option<String>> {
    let text = gh(
        bin,
        dir,
        &[
            "pr",
            "list",
            "--head",
            branch,
            "--state",
            "all",
            "--json",
            "url,state,isDraft",
        ],
    )
    .await?;
    let items: Vec<serde_json::Value> = serde_json::from_str(&text).unwrap_or_default();
    Ok(items
        .iter()
        .find_map(|item| item["url"].as_str().map(str::to_owned)))
}

impl EnvironmentService {
    /// Uses `path` as `gh` instead of looking for it on `PATH`.
    #[doc(hidden)]
    pub fn set_gh(&self, path: PathBuf) {
        let _ = self.gh.set(path);
    }

    fn base_for(record: &EnvironmentRecord, base: Option<&str>) -> Result<String> {
        let base = base
            .map(str::to_owned)
            .or_else(|| record.base_ref.clone())
            .ok_or_else(|| {
                refused(
                    "base_required",
                    "the environment was created from a detached HEAD; choose a base branch",
                )
            })?;
        if base.starts_with('-') || base.trim().is_empty() {
            return Err(AppError::Validation(format!("{base:?} is not a branch")));
        }
        Ok(base)
    }

    pub async fn preflight(&self, id: &str) -> Result<Preflight> {
        let record = self.get(id).await?;
        let repository = &record.repository;
        let live = record.worktree.is_dir();
        let worktree_dirty = live && git::is_dirty(&record.worktree).await.unwrap_or(false);
        let stale = match (live, &record.candidate_commit) {
            (true, Some(candidate)) => git::resolve_commit(&record.worktree, "HEAD")
                .await
                .is_ok_and(|head| &head != candidate),
            _ => false,
        };
        let branch_merged = match &record.base_ref {
            Some(base) => git::is_merged(repository, &record.branch, base).await,
            None => false,
        };
        let gh = match find_gh(self.gh.get()) {
            None => "missing",
            Some(bin) if gh_ready(&bin, repository).await => "ready",
            Some(_) => "signed_out",
        };
        Ok(Preflight {
            base_ref: record.base_ref.clone(),
            checkout_branch: git::current_branch(repository).await.unwrap_or(None),
            checkout_dirty: git::is_dirty(repository).await.unwrap_or(true),
            worktree_dirty,
            stale,
            branch_merged,
            remote_url: git::remote_url(repository, REMOTE).await,
            gh,
            pr_url: record.pr_url.clone(),
        })
    }

    /// Runs one handoff under the environment's lock. A repeated click finds the earlier
    /// result (a final state or a recorded `pr_url`) and returns it unchanged.
    pub async fn handoff(
        &self,
        id: &str,
        action: HandoffAction,
        base: Option<&str>,
    ) -> Result<(EnvironmentRecord, HandoffOutcome)> {
        let lock = self.lock(id)?;
        let _guard = lock.lock().await;
        let mut record = self.get(id).await?;
        let remote = git::remote_url(&record.repository, REMOTE).await;
        let outcome = self.hand_off(&mut record, action, base).await;
        match &outcome {
            Ok(done) => tracing::info!(
                id = %record.id,
                action = action.as_str(),
                remote = remote.as_deref().unwrap_or("-"),
                branch = %record.branch,
                changed = done.changed,
                pr_url = done.pr_url.as_deref().unwrap_or("-"),
                "environment handed off"
            ),
            Err(error) => tracing::info!(
                id = %record.id,
                action = action.as_str(),
                remote = remote.as_deref().unwrap_or("-"),
                branch = %record.branch,
                %error,
                "environment handoff refused"
            ),
        }
        outcome.map(|done| (record, done))
    }

    async fn hand_off(
        &self,
        record: &mut EnvironmentRecord,
        action: HandoffAction,
        base: Option<&str>,
    ) -> Result<HandoffOutcome> {
        let done = |changed, pr_url: Option<String>, compare_url| HandoffOutcome {
            action: action.as_str(),
            pr_url,
            compare_url,
            changed,
        };
        let finished = match (action, record.state) {
            (HandoffAction::Merge, EnvironmentState::HandedOff)
            | (HandoffAction::Discard { .. }, EnvironmentState::Discarded) => true,
            (_, state) if state.is_final() => {
                return Err(refused(
                    "environment_final",
                    format!("environment {} is already {}", record.id, state.as_str()),
                ))
            }
            _ => false,
        };
        if finished {
            return Ok(done(false, record.pr_url.clone(), None));
        }
        if record.state == EnvironmentState::Provisioning {
            return Err(refused(
                "environment_busy",
                format!("environment {} is still being set up", record.id),
            ));
        }
        match action {
            HandoffAction::PullRequest => self
                .pull_request(record, base)
                .await
                .map(|(changed, pr_url, compare)| done(changed, pr_url, compare)),
            HandoffAction::Merge => {
                self.merge(record, base).await?;
                self.finish(record, EnvironmentState::HandedOff).await?;
                Ok(done(true, record.pr_url.clone(), None))
            }
            HandoffAction::Discard { delete_branch } => {
                if delete_branch {
                    let base = Self::base_for(record, base)?;
                    if !git::is_merged(&record.repository, &record.branch, &base).await {
                        return Err(refused(
                            "branch_not_merged",
                            format!("{} is not merged into {base}; keep it", record.branch),
                        ));
                    }
                }
                self.finish(record, EnvironmentState::Discarded).await?;
                if delete_branch {
                    git::delete_merged_branch(&record.repository, &record.branch).await?;
                }
                Ok(done(true, record.pr_url.clone(), None))
            }
        }
    }

    /// Returns `(changed, pr_url, compare_url)`.
    async fn pull_request(
        &self,
        record: &mut EnvironmentRecord,
        base: Option<&str>,
    ) -> Result<(bool, Option<String>, Option<String>)> {
        if record.pr_url.is_some() {
            return Ok((false, record.pr_url.clone(), None));
        }
        let base = Self::base_for(record, base)?;
        let repository = record.repository.clone();
        let remote = git::remote_url(&repository, REMOTE).await.ok_or_else(|| {
            refused(
                "no_remote",
                "the repository has no origin remote to open a pull request on",
            )
        })?;
        let Some(gh_bin) = find_gh(self.gh.get()) else {
            git::push(&repository, REMOTE, &record.branch)
                .await
                .map_err(|error| refused("push_failed", error.to_string()))?;
            return Ok((
                true,
                None,
                compare_url(&remote, pr_base(&base), &record.branch),
            ));
        };
        if !gh_ready(&gh_bin, &repository).await {
            return Err(refused(
                "gh_signed_out",
                "gh is not signed in; run `gh auth login` and try again",
            ));
        }
        if let Some(url) = existing_pr(&gh_bin, &repository, &record.branch).await? {
            record.pr_url = Some(url);
            store::save(&self.pool, record).await?;
            return Ok((false, record.pr_url.clone(), None));
        }
        git::push(&repository, REMOTE, &record.branch)
            .await
            .map_err(|error| refused("push_failed", error.to_string()))?;
        let head = record
            .candidate_commit
            .clone()
            .unwrap_or_else(|| record.branch.clone());
        let title = git::subject(&repository, &record.branch)
            .await
            .unwrap_or_else(|_| format!("Prototype {}", record.branch));
        let body = self.dir(&record.id).join("pull-request.md");
        std::fs::create_dir_all(self.dir(&record.id))?;
        std::fs::write(
            &body,
            format!(
                "Prototype from RushDino environment `{}` (branch `{}`, candidate `{head}`).\n",
                record.id, record.branch
            ),
        )?;
        let body_path = body.to_string_lossy().into_owned();
        let created = gh(
            &gh_bin,
            &repository,
            &[
                "pr",
                "create",
                "--draft",
                "--base",
                pr_base(&base),
                "--head",
                &record.branch,
                "--title",
                &title,
                "--body-file",
                &body_path,
            ],
        )
        .await
        .map_err(|error| refused("pr_failed", error.to_string()))?;
        let url = created
            .lines()
            .rev()
            .find(|line| line.starts_with("https://"))
            .map(checked_pr_url)
            .transpose()?
            .ok_or_else(|| refused("pr_failed", "gh pr create printed no URL"))?;
        record.pr_url = Some(url);
        store::save(&self.pool, record).await?;
        Ok((true, record.pr_url.clone(), None))
    }

    /// Merges the base into the worktree first, so a conflict stops there and the project
    /// folder is untouched, then merges the branch into the base checked out in the folder.
    async fn merge(&self, record: &EnvironmentRecord, base: Option<&str>) -> Result<()> {
        let base = Self::base_for(record, base)?;
        let repository = &record.repository;
        if !git::branch_exists(repository, &base).await? {
            return Err(refused(
                "base_not_local",
                format!("{base} is not a local branch; merge into a local branch"),
            ));
        }
        if git::current_branch(repository).await?.as_deref() != Some(base.as_str()) {
            return Err(refused(
                "checkout_not_on_base",
                format!("check out {base} in the project folder before merging"),
            ));
        }
        if git::is_dirty(repository).await? {
            return Err(refused(
                "checkout_dirty",
                "the project folder has uncommitted changes; commit or stash them first",
            ));
        }
        if !record.worktree.is_dir() {
            return Err(refused("no_worktree", "the environment has no worktree"));
        }
        if git::is_dirty(&record.worktree).await? {
            return Err(refused(
                "worktree_dirty",
                "the environment has uncommitted changes; commit them on its branch first",
            ));
        }
        git::merge(&record.worktree, &base, false)
            .await
            .map_err(|error| {
                refused(
                    "merge_conflict",
                    format!(
                        "{base} does not merge cleanly into {}: {error}",
                        record.branch
                    ),
                )
            })?;
        git::merge(repository, &record.branch, true)
            .await
            .map_err(|error| refused("merge_failed", error.to_string()))
    }

    /// Stops the services, drops the database and removes the worktree; the row stays in
    /// `state` until the collector removes it after `TRACE_TTL`. A failed drop is recorded and
    /// retried by that removal.
    async fn finish(&self, record: &mut EnvironmentRecord, state: EnvironmentState) -> Result<()> {
        self.stop_services(record, state.as_str()).await?;
        record.error = match self.drop_data(record).await {
            Ok(()) => {
                if record.data_strategy == "postgres-template" {
                    record.data_ref = None;
                }
                None
            }
            Err(error) => Some(error.to_string()),
        };
        git::remove_worktree(&record.repository, &record.worktree).await?;
        record.state = state;
        let ttl = chrono::Duration::from_std(TRACE_TTL).unwrap_or(chrono::Duration::MAX);
        record.expires_at = chrono::Utc::now()
            .checked_add_signed(ttl)
            .map(super::timestamp);
        store::save(&self.pool, record).await
    }
}
