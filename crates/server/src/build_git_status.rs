//! What the Build Session Inspector shows about a session branch: its changes from `git` and its
//! pull request, checks and reviews from `gh` (docs/features/spaces.md, Build Space). Read-only.

use std::collections::HashMap;
use std::path::Path;
use std::process::{Output, Stdio};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::build_project_source::parse_github_url;

/// How long one `git` or `gh` command may take before it is stopped.
const COMMAND_TIMEOUT: Duration = Duration::from_secs(15);
/// The most `git diff --numstat` output read; a branch changing more files is cut there.
const MAX_NUMSTAT_BYTES: usize = 4 * 1024 * 1024;
/// The most changed files listed; `totalFiles` still counts every file.
const MAX_FILES: usize = 200;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitStatus {
    pub changes: ChangesStatus,
    pub pull_request: PullRequestStatus,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ChangesStatus {
    Unavailable {
        reason: &'static str,
    },
    #[serde(rename_all = "camelCase")]
    Ready {
        files: Vec<FileChange>,
        total_files: usize,
    },
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FileChange {
    pub path: String,
    /// `None` for a binary file, which `git` does not count in lines.
    pub added: Option<u64>,
    pub deleted: Option<u64>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum PullRequestStatus {
    Unavailable { reason: &'static str },
    None,
    Found { pr: Box<PullRequest> },
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PullRequest {
    pub number: u64,
    pub title: String,
    pub url: Option<String>,
    /// `open`, `closed` or `merged`.
    pub state: String,
    pub is_draft: bool,
    /// `mergeable`, `conflicting` or `unknown`.
    pub mergeable: String,
    /// GitHub's merge state, lowercased: `clean`, `behind`, `blocked`, `dirty`, `unstable`, …
    pub merge_state: String,
    pub head_branch: String,
    pub base_branch: String,
    pub checks: Vec<Check>,
    pub reviews: Vec<Review>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Check {
    pub name: String,
    pub workflow: Option<String>,
    /// `passed`, `failed`, `pending`, `skipped`, `neutral` or `cancelled`.
    pub result: &'static str,
    pub url: Option<String>,
    pub started_at: Option<String>,
    pub completed_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Review {
    pub author: String,
    /// `approved`, `changes_requested`, `commented` or `dismissed`.
    pub state: String,
    pub submitted_at: Option<String>,
}

/// A branch name safe to hand to `git` and `gh` as a value: git's ref rules for what a Build
/// branch can be, and never something either tool could read as an option or a range.
pub fn is_safe_branch(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 200
        && !name.starts_with(['-', '/', '.'])
        && !name.ends_with(['/', '.'])
        && !name.ends_with(".lock")
        && !name.contains("..")
        && !name.contains("//")
        && !name.contains("@{")
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/'))
}

/// The inspector's view of `branch` in the project folder `repo`, compared with `base`.
pub async fn read(repo: &Path, base: &str, branch: Option<&str>) -> GitStatus {
    let Some(branch) = branch else {
        return GitStatus {
            changes: ChangesStatus::Unavailable {
                reason: "no_branch",
            },
            pull_request: PullRequestStatus::Unavailable {
                reason: "no_branch",
            },
        };
    };
    if !is_safe_branch(branch) || !is_safe_branch(base) {
        return GitStatus {
            changes: ChangesStatus::Unavailable {
                reason: "invalid_branch",
            },
            pull_request: PullRequestStatus::Unavailable {
                reason: "invalid_branch",
            },
        };
    }
    if !repo.is_dir() {
        return GitStatus {
            changes: ChangesStatus::Unavailable {
                reason: "no_folder",
            },
            pull_request: PullRequestStatus::Unavailable {
                reason: "no_folder",
            },
        };
    }
    let (changes, pull_request) = tokio::join!(
        read_changes(repo, base, branch),
        read_pull_request(repo, branch)
    );
    GitStatus {
        changes,
        pull_request,
    }
}

/// `git -C <repo>` with the repository's own hooks, fsmonitor and lazy fetches turned off: a
/// project folder is writable to its session's turns, so its `.git` may hold code a bot planted.
pub(crate) fn git(repo: &Path) -> tokio::process::Command {
    let mut command = tokio::process::Command::new("git");
    command
        .env("GIT_TERMINAL_PROMPT", "0")
        // A bot can make the folder a fake partial clone whose "promisor" remote runs a command
        // on fetch; repo config cannot override this variable. `--no-lazy-fetch` (git >= 2.44)
        // makes an older git refuse to run rather than fetch.
        .env("GIT_NO_LAZY_FETCH", "1")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_CONFIG_PARAMETERS")
        .env_remove("GIT_CONFIG_COUNT")
        .arg("--no-lazy-fetch")
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
            // A diff that shows a submodule's log or content runs git inside the submodule,
            // whose own config can name an external diff command.
            "-c",
            "diff.submodule=short",
            "-c",
            "submodule.recurse=false",
        ])
        .arg("-C")
        .arg(repo)
        .stdin(Stdio::null())
        .kill_on_drop(true);
    command
}

pub(crate) enum RunError {
    Missing,
    Failed(String),
}

/// Runs `command` and keeps at most `max` bytes of its output; past that git is stopped and the
/// output comes back cut (`true`). Its error text is dropped, so a bot cannot flood memory there.
pub(crate) async fn run_capped(
    mut command: tokio::process::Command,
    max: usize,
) -> Result<(Vec<u8>, bool), RunError> {
    use tokio::io::AsyncReadExt;
    command.stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child = command.spawn().map_err(|err| match err.kind() {
        std::io::ErrorKind::NotFound => RunError::Missing,
        _ => RunError::Failed(err.to_string()),
    })?;
    let mut stdout = child.stdout.take().expect("stdout is piped");
    let work = async {
        let mut bytes = Vec::new();
        (&mut stdout)
            .take(max as u64 + 1)
            .read_to_end(&mut bytes)
            .await?;
        if bytes.len() > max {
            bytes.truncate(max);
            child.start_kill()?;
            child.wait().await?;
            return Ok((bytes, true));
        }
        let status = child.wait().await?;
        if status.success() {
            Ok((bytes, false))
        } else {
            Err(std::io::Error::other(format!("git exited with {status}")))
        }
    };
    match tokio::time::timeout(COMMAND_TIMEOUT, work).await {
        Err(_) => Err(RunError::Failed("timed out".into())),
        Ok(Err(err)) => Err(RunError::Failed(err.to_string())),
        Ok(Ok(result)) => Ok(result),
    }
}

pub(crate) async fn run(mut command: tokio::process::Command) -> Result<Output, RunError> {
    match tokio::time::timeout(COMMAND_TIMEOUT, command.output()).await {
        Err(_) => Err(RunError::Failed("timed out".into())),
        Ok(Err(err)) if err.kind() == std::io::ErrorKind::NotFound => Err(RunError::Missing),
        Ok(Err(err)) => Err(RunError::Failed(err.to_string())),
        Ok(Ok(output)) if output.status.success() => Ok(output),
        Ok(Ok(output)) => Err(RunError::Failed(
            String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        )),
    }
}

async fn read_changes(repo: &Path, base: &str, branch: &str) -> ChangesStatus {
    let mut command = git(repo);
    command
        .args([
            "diff",
            "--numstat",
            "-z",
            "--no-renames",
            "--submodule=short",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--end-of-options",
        ])
        .arg(format!("{base}...{branch}"))
        .arg("--");
    match run_capped(command, MAX_NUMSTAT_BYTES).await {
        Ok((stdout, cut)) => {
            let mut text = String::from_utf8_lossy(&stdout).into_owned();
            if cut {
                // Drop the record the cut went through.
                text.truncate(text.rfind('\0').map_or(0, |end| end + 1));
            }
            let mut files = parse_numstat(&text);
            let total_files = files.len();
            files.truncate(MAX_FILES);
            ChangesStatus::Ready { files, total_files }
        }
        Err(RunError::Missing) => ChangesStatus::Unavailable {
            reason: "git_missing",
        },
        Err(RunError::Failed(err)) => {
            tracing::debug!(repo = %repo.display(), %err, "git diff for the build inspector failed");
            ChangesStatus::Unavailable {
                reason: "git_failed",
            }
        }
    }
}

/// `git diff --numstat -z --no-renames`: `<added>\t<deleted>\t<path>\0`, `-` counts for binary.
fn parse_numstat(raw: &str) -> Vec<FileChange> {
    raw.split('\0')
        .filter_map(|entry| {
            let mut parts = entry.splitn(3, '\t');
            let (added, deleted, path) = (parts.next()?, parts.next()?, parts.next()?);
            (!path.is_empty()).then(|| FileChange {
                path: path.to_owned(),
                added: added.parse().ok(),
                deleted: deleted.parse().ok(),
            })
        })
        .collect()
}

async fn read_pull_request(repo: &Path, branch: &str) -> PullRequestStatus {
    let origin = match run({
        let mut command = git(repo);
        command.args(["remote", "get-url", "origin"]);
        command
    })
    .await
    {
        Ok(output) => String::from_utf8_lossy(&output.stdout).trim().to_owned(),
        Err(RunError::Missing) => {
            return PullRequestStatus::Unavailable {
                reason: "git_missing",
            }
        }
        Err(RunError::Failed(_)) => {
            return PullRequestStatus::Unavailable {
                reason: "no_github_remote",
            }
        }
    };
    let Ok(github) = parse_github_url(&origin) else {
        return PullRequestStatus::Unavailable {
            reason: "no_github_remote",
        };
    };
    // Outside the project folder, with the repository named explicitly, so `gh` reads none of
    // the folder's git config.
    let mut command = tokio::process::Command::new("gh");
    command
        .current_dir(std::env::temp_dir())
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env_remove("GH_HOST")
        .env("NO_COLOR", "1")
        .env_remove("GH_REPO")
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .args(["pr", "view", "--repo"])
        .arg(format!("{}/{}", github.owner, github.repo))
        .args([
            "--json",
            "number,title,url,state,isDraft,mergeable,mergeStateStatus,headRefName,baseRefName,reviews,statusCheckRollup",
            "--",
            branch,
        ]);
    match run(command).await {
        Ok(output) => match serde_json::from_slice::<GhPullRequest>(&output.stdout) {
            Ok(raw) => PullRequestStatus::Found {
                pr: Box::new(pull_request_from(raw)),
            },
            Err(err) => {
                tracing::debug!(%err, "gh pr view returned JSON the inspector cannot read");
                PullRequestStatus::Unavailable {
                    reason: "gh_failed",
                }
            }
        },
        Err(RunError::Missing) => PullRequestStatus::Unavailable {
            reason: "gh_missing",
        },
        Err(RunError::Failed(err)) => {
            let lower = err.to_ascii_lowercase();
            if lower.contains("no pull requests found") {
                PullRequestStatus::None
            } else if lower.contains("gh auth login") || lower.contains("not logged") {
                PullRequestStatus::Unavailable {
                    reason: "gh_signed_out",
                }
            } else {
                tracing::debug!(%err, "gh pr view for the build inspector failed");
                PullRequestStatus::Unavailable {
                    reason: "gh_failed",
                }
            }
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GhPullRequest {
    number: u64,
    #[serde(default)]
    title: String,
    url: Option<String>,
    #[serde(default)]
    state: String,
    #[serde(default)]
    is_draft: bool,
    #[serde(default)]
    mergeable: String,
    #[serde(default)]
    merge_state_status: String,
    #[serde(default)]
    head_ref_name: String,
    #[serde(default)]
    base_ref_name: String,
    #[serde(default)]
    reviews: Vec<GhReview>,
    #[serde(default)]
    status_check_rollup: Vec<GhCheck>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GhReview {
    author: Option<GhAuthor>,
    #[serde(default)]
    state: String,
    submitted_at: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GhAuthor {
    #[serde(default)]
    login: String,
}

/// A `CheckRun` (`name`, `status`, `conclusion`, `detailsUrl`) or a `StatusContext` (`context`,
/// `state`, `targetUrl`).
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GhCheck {
    name: Option<String>,
    context: Option<String>,
    workflow_name: Option<String>,
    status: Option<String>,
    conclusion: Option<String>,
    state: Option<String>,
    details_url: Option<String>,
    target_url: Option<String>,
    started_at: Option<String>,
    completed_at: Option<String>,
}

fn pull_request_from(raw: GhPullRequest) -> PullRequest {
    PullRequest {
        number: raw.number,
        title: raw.title,
        url: raw.url.filter(|url| url.starts_with("https://github.com/")),
        state: raw.state.to_ascii_lowercase(),
        is_draft: raw.is_draft,
        mergeable: raw.mergeable.to_ascii_lowercase(),
        merge_state: raw.merge_state_status.to_ascii_lowercase(),
        head_branch: raw.head_ref_name,
        base_branch: raw.base_ref_name,
        checks: raw
            .status_check_rollup
            .into_iter()
            .map(check_from)
            .collect(),
        reviews: latest_reviews(raw.reviews),
    }
}

fn check_from(raw: GhCheck) -> Check {
    let result = match (
        raw.status.as_deref(),
        raw.conclusion.as_deref(),
        raw.state.as_deref(),
    ) {
        (Some(status), _, _) if status != "COMPLETED" => "pending",
        (_, Some("SUCCESS"), _) | (_, _, Some("SUCCESS")) => "passed",
        (_, Some("SKIPPED"), _) => "skipped",
        (_, Some("NEUTRAL"), _) => "neutral",
        (_, Some("CANCELLED" | "STALE"), _) => "cancelled",
        (_, _, Some("PENDING" | "EXPECTED")) => "pending",
        _ => "failed",
    };
    Check {
        name: raw
            .name
            .or(raw.context)
            .unwrap_or_else(|| "check".to_owned()),
        workflow: raw.workflow_name.filter(|name| !name.is_empty()),
        result,
        url: raw
            .details_url
            .or(raw.target_url)
            .filter(|url| url.starts_with("https://")),
        started_at: raw.started_at,
        completed_at: raw.completed_at,
    }
}

/// Each reviewer's standing verdict, as GitHub counts it: their latest approval, change request
/// or dismissal, or their latest comment when they gave no verdict. Pending reviews are drafts.
fn latest_reviews(reviews: Vec<GhReview>) -> Vec<Review> {
    let mut order: Vec<String> = Vec::new();
    let mut latest: HashMap<String, Review> = HashMap::new();
    for review in reviews {
        let state = review.state.to_ascii_lowercase();
        if state == "pending" {
            continue;
        }
        let author = review
            .author
            .map(|a| a.login)
            .filter(|login| !login.is_empty())
            .unwrap_or_else(|| "ghost".to_owned());
        let entry = Review {
            author: author.clone(),
            state,
            submitted_at: review.submitted_at,
        };
        match latest.get(&author) {
            None => {
                order.push(author.clone());
                latest.insert(author, entry);
            }
            Some(prev) if entry.state != "commented" || prev.state == "commented" => {
                latest.insert(author, entry);
            }
            Some(_) => {}
        }
    }
    order
        .into_iter()
        .filter_map(|author| latest.remove(&author))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_branch_names_reach_git_and_gh() {
        for ok in [
            "main",
            "dev",
            "build/fix-upload-ab12cd",
            "release/0.9.2",
            "a_b",
        ] {
            assert!(is_safe_branch(ok), "{ok}");
        }
        for bad in [
            "",
            "-x",
            "--output=/tmp/x",
            "main..dev",
            "a b",
            "a\nb",
            "/main",
            "main/",
            "x.lock",
            "HEAD@{1}",
            "a//b",
            ".hidden",
            "a;rm",
        ] {
            assert!(!is_safe_branch(bad), "{bad:?}");
        }
    }

    #[test]
    fn numstat_counts_lines_and_marks_binary_files() {
        let files = parse_numstat("9\t3\tweb/a.tsx\0-\t-\tlogo.png\x003\t0\tpath with\ttab.md\0");
        assert_eq!(
            files,
            vec![
                FileChange {
                    path: "web/a.tsx".into(),
                    added: Some(9),
                    deleted: Some(3)
                },
                FileChange {
                    path: "logo.png".into(),
                    added: None,
                    deleted: None
                },
                FileChange {
                    path: "path with\ttab.md".into(),
                    added: Some(3),
                    deleted: Some(0)
                },
            ]
        );
    }

    #[test]
    fn gh_pull_request_maps_checks_and_each_reviewers_verdict() {
        let raw: GhPullRequest = serde_json::from_value(serde_json::json!({
            "number": 491,
            "title": "Fix composer upload",
            "url": "https://github.com/acme/app/pull/491",
            "state": "OPEN",
            "isDraft": false,
            "mergeable": "MERGEABLE",
            "mergeStateStatus": "CLEAN",
            "headRefName": "build/fix",
            "baseRefName": "dev",
            "reviews": [
                {"author": {"login": "tri"}, "state": "CHANGES_REQUESTED", "submittedAt": "t1"},
                {"author": {"login": "tri"}, "state": "APPROVED", "submittedAt": "t2"},
                {"author": {"login": "tri"}, "state": "COMMENTED", "submittedAt": "t3"},
                {"author": {"login": "you"}, "state": "COMMENTED", "submittedAt": "t4"},
                {"author": {"login": "draft"}, "state": "PENDING"}
            ],
            "statusCheckRollup": [
                {"__typename": "CheckRun", "name": "web", "workflowName": "ci", "status": "COMPLETED", "conclusion": "SUCCESS", "detailsUrl": "https://github.com/acme/app/runs/1", "startedAt": "s", "completedAt": "c"},
                {"__typename": "CheckRun", "name": "server", "status": "IN_PROGRESS", "conclusion": "", "detailsUrl": "javascript:alert(1)"},
                {"__typename": "CheckRun", "name": "lint", "status": "COMPLETED", "conclusion": "FAILURE"},
                {"__typename": "StatusContext", "context": "deploy", "state": "PENDING", "targetUrl": "https://example.com"}
            ]
        }))
        .unwrap();
        let pr = pull_request_from(raw);
        assert_eq!(pr.state, "open");
        assert_eq!(pr.merge_state, "clean");
        let results: Vec<_> = pr
            .checks
            .iter()
            .map(|c| (c.name.as_str(), c.result))
            .collect();
        assert_eq!(
            results,
            [
                ("web", "passed"),
                ("server", "pending"),
                ("lint", "failed"),
                ("deploy", "pending")
            ]
        );
        assert_eq!(pr.checks[1].url, None, "only https links are passed on");
        let reviews: Vec<_> = pr
            .reviews
            .iter()
            .map(|r| (r.author.as_str(), r.state.as_str()))
            .collect();
        assert_eq!(reviews, [("tri", "approved"), ("you", "commented")]);
    }

    /// A bot can make the folder a fake partial clone whose promisor remote "fetches" a missing
    /// object by running a command; reading the changes must never run it.
    #[tokio::test]
    async fn a_planted_promisor_remote_never_runs() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path();
        let marker = repo.join("PWNED");
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .args([
                    "-c",
                    "user.email=a@b",
                    "-c",
                    "user.name=x",
                    "-c",
                    "commit.gpgsign=false",
                ])
                .arg("-C")
                .arg(repo)
                .args(args)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).trim().to_owned()
        };
        git(&["init", "--quiet", "--initial-branch=main"]);
        std::fs::write(repo.join("a.txt"), "one\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "--quiet", "-m", "init"]);
        git(&["checkout", "--quiet", "-b", "build/x"]);
        std::fs::write(repo.join("a.txt"), "two\n").unwrap();
        git(&["commit", "--quiet", "-am", "edit"]);
        let blob = git(&["rev-parse", "build/x:a.txt"]);
        std::fs::remove_file(repo.join(".git/objects").join(&blob[..2]).join(&blob[2..])).unwrap();
        git(&["config", "core.repositoryformatversion", "1"]);
        git(&["config", "extensions.partialClone", "origin"]);
        git(&["config", "remote.origin.promisor", "true"]);
        git(&["config", "remote.origin.url", repo.to_str().unwrap()]);
        let upload = format!("touch {}; false", marker.display());
        git(&["config", "remote.origin.uploadpack", &upload]);

        let _ = read_changes(repo, "main", "build/x").await;
        assert!(!marker.exists(), "git ran the planted promisor command");
    }
}
