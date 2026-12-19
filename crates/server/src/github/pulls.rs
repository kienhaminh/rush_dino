//! What RushDino shows of a pull request: a short status for task cards, and the whole review
//! picture (description, checks, reviews, comments, files) for the task's pull request dialog.
//! Both come from GitHub's GraphQL API; GitHub's enums are read as text, so a value GitHub adds
//! later reads as "unknown" instead of failing the whole answer.

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use rushdino_common::{AppError, Result};

use super::client::{GithubApi, PullRef};

/// At most this many pull requests per status query.
const BATCH: usize = 25;
const MAX_BODY_CHARS: usize = 20_000;
const MAX_NOTE_CHARS: usize = 4_000;

const STATUS_FIELDS: &str = "
fragment Status on PullRequest {
  id number title url state isDraft viewerDidAuthor updatedAt
  author { login }
  baseRefName headRefName headRefOid
  mergeable mergeStateStatus reviewDecision
  lastCommit: commits(last: 1) { nodes { commit { statusCheckRollup { state } } } }
}";

const DETAIL_QUERY: &str = "
query RushDinoPull($owner: String!, $name: String!, $number: Int!) {
  viewer { login }
  repository(owner: $owner, name: $name) {
    pullRequest(number: $number) {
      ...Status
      body additions deletions changedFiles
      files(first: 100) { totalCount nodes { path additions deletions changeType } }
      reviews(last: 30) { nodes { author { login } state body submittedAt } }
      comments(last: 30) { nodes { author { login } body createdAt } }
      checkRuns: commits(last: 1) { nodes { commit { statusCheckRollup { contexts(first: 100) {
        nodes {
          __typename
          ... on CheckRun { name status conclusion detailsUrl }
          ... on StatusContext { context state targetUrl }
        }
      } } } } }
    }
  }
}";

/// Where a pull request is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Open,
    Draft,
    Merged,
    Closed,
}

/// The combined result of the head commit's checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Checks {
    Passing,
    Failing,
    Pending,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewDecision {
    Approved,
    ChangesRequested,
    ReviewRequired,
}

/// Whether an open pull request can be merged now, and if not, what stands in the way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mergeability {
    /// GitHub reports it clean: nothing blocks a merge.
    Ready,
    /// The base branch moved on and the repository wants the branch updated first.
    Behind,
    /// Reviews, required checks or branch rules are not satisfied yet.
    Blocked,
    Conflicts,
    /// GitHub is still working it out.
    Checking,
}

/// A pull request's state in a few words, for task cards and notes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PullStatus {
    pub url: String,
    pub number: u64,
    pub title: String,
    pub stage: Stage,
    pub checks: Option<Checks>,
    pub review: Option<ReviewDecision>,
    /// Only for an open pull request.
    pub merge: Option<Mergeability>,
    pub author: Option<String>,
    /// The account RushDino uses opened it, so GitHub will not let it approve.
    pub yours: bool,
    pub base: String,
    pub head: String,
    pub sha: String,
    pub updated_at: String,
    #[serde(skip)]
    pub node_id: String,
    /// GitHub's own words, for the legacy fields of the dialog's answer.
    #[serde(skip)]
    raw_state: String,
    #[serde(skip)]
    raw_mergeable: String,
    #[serde(skip)]
    raw_merge_state: String,
}

#[derive(Deserialize)]
struct Login {
    login: String,
}

#[derive(Deserialize)]
struct Nodes<T> {
    #[serde(default = "Vec::new")]
    nodes: Vec<Option<T>>,
}

impl<T> Nodes<T> {
    fn into_items(self) -> impl Iterator<Item = T> {
        self.nodes.into_iter().flatten()
    }
}

#[derive(Deserialize)]
struct CommitNode<R> {
    commit: CommitRollup<R>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CommitRollup<R> {
    status_check_rollup: Option<R>,
}

#[derive(Deserialize)]
struct RollupState {
    state: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawStatus {
    id: String,
    number: u64,
    title: String,
    url: String,
    state: String,
    is_draft: bool,
    #[serde(default)]
    viewer_did_author: bool,
    updated_at: String,
    author: Option<Login>,
    base_ref_name: String,
    head_ref_name: String,
    head_ref_oid: String,
    mergeable: String,
    merge_state_status: String,
    review_decision: Option<String>,
    last_commit: Option<Nodes<CommitNode<RollupState>>>,
}

impl RawStatus {
    fn into_status(self) -> PullStatus {
        let stage = match (self.state.as_str(), self.is_draft) {
            ("MERGED", _) => Stage::Merged,
            ("CLOSED", _) => Stage::Closed,
            (_, true) => Stage::Draft,
            _ => Stage::Open,
        };
        let rollup = self
            .last_commit
            .and_then(|commits| commits.into_items().last())
            .and_then(|node| node.commit.status_check_rollup);
        let checks = rollup.and_then(|rollup| match rollup.state.as_str() {
            "SUCCESS" => Some(Checks::Passing),
            "FAILURE" | "ERROR" => Some(Checks::Failing),
            "PENDING" | "EXPECTED" => Some(Checks::Pending),
            _ => None,
        });
        let review = self
            .review_decision
            .as_deref()
            .and_then(|decision| match decision {
                "APPROVED" => Some(ReviewDecision::Approved),
                "CHANGES_REQUESTED" => Some(ReviewDecision::ChangesRequested),
                "REVIEW_REQUIRED" => Some(ReviewDecision::ReviewRequired),
                _ => None,
            });
        let merge = (stage == Stage::Open).then(|| {
            if self.mergeable == "CONFLICTING" {
                return Mergeability::Conflicts;
            }
            match self.merge_state_status.as_str() {
                "CLEAN" => Mergeability::Ready,
                "BEHIND" => Mergeability::Behind,
                "DIRTY" => Mergeability::Conflicts,
                "UNKNOWN" => Mergeability::Checking,
                _ => Mergeability::Blocked,
            }
        });
        PullStatus {
            url: self.url,
            number: self.number,
            title: self.title,
            stage,
            checks,
            review,
            merge,
            author: self.author.map(|author| author.login),
            yours: self.viewer_did_author,
            base: self.base_ref_name,
            head: self.head_ref_name,
            sha: self.head_ref_oid,
            updated_at: self.updated_at,
            node_id: self.id,
            raw_state: self.state,
            raw_mergeable: self.mergeable,
            raw_merge_state: self.merge_state_status,
        }
    }
}

/// The batched query for `count` pull requests, each aliased `p<i>`.
fn status_query(count: usize) -> String {
    let params: Vec<String> = (0..count)
        .map(|i| format!("$o{i}: String!, $n{i}: String!, $x{i}: Int!"))
        .collect();
    let fields: String = (0..count)
        .map(|i| {
            format!(
                "\n  p{i}: repository(owner: $o{i}, name: $n{i}) {{ pullRequest(number: $x{i}) {{ ...Status }} }}"
            )
        })
        .collect();
    format!(
        "query RushDinoTaskPulls({}) {{\n  viewer {{ login }}{fields}\n}}\n{STATUS_FIELDS}",
        params.join(", ")
    )
}

/// The statuses of `pulls`, in order; `None` where GitHub did not answer for one (deleted, or
/// a repository this account cannot see). Also the account's login.
pub async fn statuses(
    api: &GithubApi,
    pulls: &[PullRef],
) -> Result<(String, Vec<Option<PullStatus>>)> {
    let mut login = String::new();
    let mut found = Vec::with_capacity(pulls.len());
    for chunk in pulls.chunks(BATCH) {
        let mut variables = Map::new();
        for (i, pull) in chunk.iter().enumerate() {
            variables.insert(format!("o{i}"), json!(pull.owner));
            variables.insert(format!("n{i}"), json!(pull.repo));
            variables.insert(format!("x{i}"), json!(pull.number));
        }
        let data: Map<String, Value> = api
            .graphql(&status_query(chunk.len()), Value::Object(variables))
            .await?;
        if let Some(viewer) = data
            .get("viewer")
            .and_then(|viewer| viewer["login"].as_str())
        {
            login = viewer.to_owned();
        }
        for i in 0..chunk.len() {
            let raw = data
                .get(&format!("p{i}"))
                .map(|repo| repo["pullRequest"].clone())
                .filter(|pull| !pull.is_null())
                .and_then(|pull| serde_json::from_value::<RawStatus>(pull).ok());
            found.push(raw.map(RawStatus::into_status));
        }
    }
    Ok((login, found))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileChange {
    pub path: String,
    pub additions: u64,
    pub deletions: u64,
    /// added, deleted, renamed, copied, modified or changed.
    pub change: String,
}

/// One check run or commit status on the head commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckRun {
    pub name: String,
    /// passing, failing, pending, skipped or neutral.
    pub state: &'static str,
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewEntry {
    pub author: String,
    /// approved, changes_requested, commented, dismissed or pending.
    pub state: String,
    pub body: String,
    pub at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommentEntry {
    pub author: String,
    pub body: String,
    pub at: String,
}

/// Everything the task's pull request dialog shows. The first fields keep the dialog's earlier
/// answer, so an older desktop still reads it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PullDetail {
    pub url: String,
    pub number: u64,
    pub title: String,
    /// GitHub's REST words: open or closed (merged ones are closed).
    pub state: String,
    pub base: String,
    pub head: String,
    pub sha: String,
    pub merged: bool,
    pub draft: bool,
    pub mergeable: Option<bool>,
    /// GitHub's REST words: clean, blocked, behind, dirty, unstable, has_hooks, draft or unknown.
    pub mergeable_state: String,
    pub status: PullStatus,
    /// The login RushDino acts as.
    pub viewer: String,
    /// GitHub lets this account approve or ask for changes: open, and not its own.
    pub can_review: bool,
    pub body: String,
    pub additions: u64,
    pub deletions: u64,
    pub changed_files: u64,
    pub files: Vec<FileChange>,
    pub check_runs: Vec<CheckRun>,
    pub reviews: Vec<ReviewEntry>,
    pub comments: Vec<CommentEntry>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawFile {
    path: String,
    additions: u64,
    deletions: u64,
    change_type: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawReview {
    author: Option<Login>,
    state: String,
    #[serde(default)]
    body: String,
    submitted_at: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawComment {
    author: Option<Login>,
    #[serde(default)]
    body: String,
    created_at: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawContext {
    #[serde(rename = "__typename")]
    kind: String,
    name: Option<String>,
    status: Option<String>,
    conclusion: Option<String>,
    details_url: Option<String>,
    context: Option<String>,
    state: Option<String>,
    target_url: Option<String>,
}

#[derive(Deserialize)]
struct Contexts {
    contexts: Nodes<RawContext>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawDetail {
    #[serde(flatten)]
    status: RawStatus,
    #[serde(default)]
    body: String,
    additions: u64,
    deletions: u64,
    changed_files: u64,
    files: Option<Nodes<RawFile>>,
    reviews: Option<Nodes<RawReview>>,
    comments: Option<Nodes<RawComment>>,
    check_runs: Option<Nodes<CommitNode<Contexts>>>,
}

impl RawContext {
    fn into_check(self) -> Option<CheckRun> {
        let (name, state, url) = match self.kind.as_str() {
            "CheckRun" => {
                let state = match (self.status.as_deref(), self.conclusion.as_deref()) {
                    (Some("COMPLETED"), Some("SUCCESS")) => "passing",
                    (Some("COMPLETED"), Some("SKIPPED")) => "skipped",
                    (Some("COMPLETED"), Some("NEUTRAL")) => "neutral",
                    (Some("COMPLETED"), _) => "failing",
                    _ => "pending",
                };
                (self.name?, state, self.details_url)
            }
            "StatusContext" => {
                let state = match self.state.as_deref() {
                    Some("SUCCESS") => "passing",
                    Some("FAILURE" | "ERROR") => "failing",
                    _ => "pending",
                };
                (self.context?, state, self.target_url)
            }
            _ => return None,
        };
        let url = url.filter(|url| url.starts_with("https://"));
        Some(CheckRun { name, state, url })
    }
}

fn author(login: Option<Login>) -> String {
    login.map_or_else(|| "ghost".to_owned(), |login| login.login)
}

fn clip(text: String, max: usize) -> String {
    if text.chars().count() <= max {
        return text;
    }
    let cut: String = text.chars().take(max).collect();
    format!("{cut}\n\n…")
}

/// The dialog's picture of `pull`.
pub async fn detail(api: &GithubApi, pull: &PullRef) -> Result<PullDetail> {
    let variables = json!({ "owner": pull.owner, "name": pull.repo, "number": pull.number });
    let data: Value = api
        .graphql(&format!("{DETAIL_QUERY}\n{STATUS_FIELDS}"), variables)
        .await?;
    let viewer = data["viewer"]["login"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let raw = data["repository"]["pullRequest"].clone();
    if raw.is_null() {
        return Err(AppError::NotFound(
            "GitHub did not find this pull request, or this account cannot see it.".into(),
        ));
    }
    let raw: RawDetail = serde_json::from_value(raw).map_err(|_| {
        AppError::Provider("GitHub answered in an unexpected shape. Try again.".into())
    })?;
    let status = raw.status.into_status();
    let check_runs = raw
        .check_runs
        .and_then(|commits| commits.into_items().last())
        .and_then(|node| node.commit.status_check_rollup)
        .map(|rollup| {
            rollup
                .contexts
                .into_items()
                .filter_map(RawContext::into_check)
                .collect()
        })
        .unwrap_or_default();
    let files = raw
        .files
        .map(|files| {
            files
                .into_items()
                .map(|file| FileChange {
                    path: file.path,
                    additions: file.additions,
                    deletions: file.deletions,
                    change: file.change_type.to_ascii_lowercase(),
                })
                .collect()
        })
        .unwrap_or_default();
    let reviews = raw
        .reviews
        .map(|reviews| {
            reviews
                .into_items()
                .map(|review| ReviewEntry {
                    author: author(review.author),
                    state: review.state.to_ascii_lowercase(),
                    body: clip(review.body, MAX_NOTE_CHARS),
                    at: review.submitted_at,
                })
                .collect()
        })
        .unwrap_or_default();
    let comments = raw
        .comments
        .map(|comments| {
            comments
                .into_items()
                .map(|comment| CommentEntry {
                    author: author(comment.author),
                    body: clip(comment.body, MAX_NOTE_CHARS),
                    at: comment.created_at,
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(PullDetail {
        url: status.url.clone(),
        number: status.number,
        title: status.title.clone(),
        state: if status.raw_state == "OPEN" {
            "open"
        } else {
            "closed"
        }
        .to_owned(),
        base: status.base.clone(),
        head: status.head.clone(),
        sha: status.sha.clone(),
        merged: status.stage == Stage::Merged,
        draft: status.stage == Stage::Draft,
        mergeable: match status.raw_mergeable.as_str() {
            "MERGEABLE" => Some(true),
            "CONFLICTING" => Some(false),
            _ => None,
        },
        mergeable_state: status.raw_merge_state.to_ascii_lowercase(),
        viewer,
        can_review: status.stage == Stage::Open && !status.yours,
        body: clip(raw.body, MAX_BODY_CHARS),
        additions: raw.additions,
        deletions: raw.deletions,
        changed_files: raw.changed_files,
        files,
        check_runs,
        reviews,
        comments,
        status,
    })
}

#[cfg(test)]
#[path = "pulls_tests.rs"]
pub(crate) mod tests;
