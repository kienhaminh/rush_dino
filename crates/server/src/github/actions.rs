//! What the operator can do to a task's pull request besides merging: review it, comment on it,
//! mark a draft ready, and bring its branch up to date. Each one names the head commit the
//! operator looked at where GitHub can check it, so a push in between makes GitHub refuse
//! instead of applying the decision to code nobody saw.

use reqwest::Method;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};

use rushdino_common::{AppError, Result};

use super::client::{GithubApi, PullRef};

/// GitHub takes up to 65,536 characters; RushDino sends less.
pub(crate) const MAX_TEXT_CHARS: usize = 20_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReviewEvent {
    Approve,
    RequestChanges,
    Comment,
}

impl ReviewEvent {
    fn github(self) -> &'static str {
        match self {
            Self::Approve => "APPROVE",
            Self::RequestChanges => "REQUEST_CHANGES",
            Self::Comment => "COMMENT",
        }
    }

    /// For the task's history: "approved", "requested changes on", "reviewed".
    pub(crate) fn verb(self) -> &'static str {
        match self {
            Self::Approve => "approved",
            Self::RequestChanges => "requested changes on",
            Self::Comment => "reviewed",
        }
    }
}

pub(crate) fn valid_sha(sha: &str) -> bool {
    sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit())
}

fn reviewed_sha(sha: &str) -> Result<&str> {
    valid_sha(sha).then_some(sha).ok_or_else(|| {
        AppError::Validation("Name the full head commit you reviewed (40 hex digits).".into())
    })
}

/// Trimmed text, or an error when it is required and empty, or too long.
pub(crate) fn text(body: Option<&str>, required: bool) -> Result<Option<String>> {
    let body = body.map(str::trim).filter(|body| !body.is_empty());
    match body {
        None if required => Err(AppError::Validation("Write what you want to say.".into())),
        Some(body) if body.chars().count() > MAX_TEXT_CHARS => Err(AppError::Validation(format!(
            "Keep it under {MAX_TEXT_CHARS} characters."
        ))),
        body => Ok(body.map(str::to_owned)),
    }
}

/// Submits a review of `sha`. Asking for changes and a plain review need words; an approval
/// may have none.
pub async fn review(
    api: &GithubApi,
    pull: &PullRef,
    sha: &str,
    event: ReviewEvent,
    body: Option<&str>,
) -> Result<()> {
    let sha = reviewed_sha(sha)?;
    let body = text(body, event != ReviewEvent::Approve)?;
    let mut payload = json!({ "commit_id": sha, "event": event.github() });
    if let Some(body) = body {
        payload["body"] = Value::String(body);
    }
    api.rest(
        Method::POST,
        &format!("{}/reviews", pull.rest_path()),
        Some(&payload),
    )
    .await?;
    Ok(())
}

/// Adds a comment to the pull request's conversation.
pub async fn comment(api: &GithubApi, pull: &PullRef, body: &str) -> Result<()> {
    let body = text(Some(body), true)?.unwrap_or_default();
    api.rest(
        Method::POST,
        &format!("{}/comments", pull.issue_path()),
        Some(&json!({ "body": body })),
    )
    .await?;
    Ok(())
}

/// Marks a draft ready for review. Only GraphQL can.
pub async fn ready(api: &GithubApi, pull: &PullRef) -> Result<()> {
    let found: Value = api
        .graphql(
            "query RushDinoPullId($owner: String!, $name: String!, $number: Int!) {
               repository(owner: $owner, name: $name) { pullRequest(number: $number) { id isDraft } }
             }",
            json!({ "owner": pull.owner, "name": pull.repo, "number": pull.number }),
        )
        .await?;
    let found = &found["repository"]["pullRequest"];
    let Some(id) = found["id"].as_str() else {
        return Err(AppError::NotFound(
            "GitHub did not find this pull request, or this account cannot see it.".into(),
        ));
    };
    if found["isDraft"] == Value::Bool(false) {
        return Ok(());
    }
    let done: Value = api
        .mutate(
            "mutation RushDinoReady($id: ID!) {
               markPullRequestReadyForReview(input: { pullRequestId: $id }) { pullRequest { isDraft } }
             }",
            json!({ "id": id }),
        )
        .await?;
    if done["markPullRequestReadyForReview"]["pullRequest"]["isDraft"] != Value::Bool(false) {
        return Err(AppError::Conflict(
            "GitHub did not mark it ready for review. Refresh and try again.".into(),
        ));
    }
    Ok(())
}

/// Merges the base branch into the pull request's branch on GitHub, if the branch still ends at
/// `sha`.
pub async fn update_branch(api: &GithubApi, pull: &PullRef, sha: &str) -> Result<()> {
    let sha = reviewed_sha(sha)?;
    api.rest(
        Method::PUT,
        &format!("{}/update-branch", pull.rest_path()),
        Some(&json!({ "expected_head_sha": sha })),
    )
    .await?;
    Ok(())
}
