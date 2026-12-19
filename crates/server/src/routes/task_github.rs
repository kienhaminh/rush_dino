//! A task's GitHub pull request, for the operator: its status and review picture, and reviewing,
//! commenting, marking it ready, updating its branch and merging it, as the GitHub account this
//! machine already has. Mount only on the signed operator API. Task evidence is untrusted,
//! including links written by bots: a link selects a pull request only when the task holds
//! exactly that link, and requests go only to GitHub's API, never to the link itself.
use axum::{
    extract::{Path, Query, State},
    Json,
};
use reqwest::{Client, RequestBuilder, StatusCode};
use rushdino_agent::BotTaskStore;
use rushdino_common::{AppError, Result};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{
    github::{
        actions::{self, valid_sha, ReviewEvent},
        pulls::{self, PullDetail},
        GithubApi, PullRef, TrackedView,
    },
    state::AppState,
};

/// What a history note quotes of the operator's own words.
const QUOTE_MAX_CHARS: usize = 1_500;

#[derive(Deserialize)]
pub struct InspectQuery {
    url: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MergeRequest {
    url: String,
    sha: String,
    base: String,
    method: MergeMethod,
}

#[derive(Deserialize, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
enum MergeMethod {
    Merge,
    Squash,
    Rebase,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReviewRequest {
    url: String,
    /// The head commit the operator reviewed.
    sha: String,
    event: ReviewEvent,
    #[serde(default)]
    body: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CommentRequest {
    url: String,
    body: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReadyRequest {
    url: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateBranchRequest {
    url: String,
    /// The head commit the operator saw; GitHub refuses if the branch moved since.
    sha: String,
}

#[derive(Deserialize)]
struct Branch {
    #[serde(rename = "ref")]
    name: String,
    sha: String,
}

#[derive(Deserialize)]
struct PullRequest {
    html_url: String,
    base: Branch,
    head: Branch,
    state: String,
    merged: bool,
    draft: bool,
    mergeable: Option<bool>,
    mergeable_state: String,
}

#[derive(Deserialize)]
struct MergeResult {
    merged: bool,
    sha: Option<String>,
}

/// The pull request `url` names, if the task links exactly that URL.
fn linked_pull(url: &str, evidence: &[String]) -> Result<PullRef> {
    let pull = PullRef::parse(url)
        .ok_or_else(|| AppError::Validation("Expected a GitHub pull request URL.".into()))?;
    if !evidence.iter().any(|link| link == url) {
        return Err(AppError::forbidden(
            "unlinked_pull_request",
            "This pull request is not linked to the task.",
        ));
    }
    Ok(pull)
}

async fn linked(state: &AppState, id: &str, url: &str) -> Result<(PullRef, GithubApi)> {
    let evidence = rushdino_agent::task_evidence::urls(&state.pool(), id).await?;
    let pull = linked_pull(url, &evidence)?;
    let api = state.github.api_or_signed_out().await?;
    Ok((pull, api))
}

fn unavailable(_: reqwest::Error) -> AppError {
    AppError::Provider(
        "Could not confirm the GitHub response. Refresh the pull request before retrying.".into(),
    )
}

async fn send<T: DeserializeOwned>(request: RequestBuilder) -> Result<T> {
    // Never forward arbitrary upstream error bodies, headers or URLs.
    let response = request.send().await.map_err(unavailable)?;
    match response.status() {
        StatusCode::OK => response.json().await.map_err(unavailable),
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Err(AppError::forbidden(
            "github_denied", "GitHub denied access. Check the account's permissions and rate limits.",
        )),
        StatusCode::NOT_FOUND => Err(AppError::NotFound("Pull request not found or inaccessible.".into())),
        StatusCode::CONFLICT | StatusCode::METHOD_NOT_ALLOWED | StatusCode::UNPROCESSABLE_ENTITY =>
            Err(AppError::Conflict("GitHub declined the merge. Refresh and check the head, repository rules and merge method.".into())),
        _ => Err(AppError::Provider("Unexpected GitHub response. Refresh the pull request before retrying.".into())),
    }
}

/// The merge's own REST calls, checked against what the operator reviewed.
struct GitHub {
    client: Client,
    api: String,
    token: String,
}

impl GitHub {
    fn new(github: &GithubApi, pull: &PullRef) -> Self {
        Self {
            client: github.http.clone(),
            api: format!("{}{}", github.base, pull.rest_path()),
            token: github.token.value.clone(),
        }
    }

    async fn fetch(&self, url: &str) -> Result<PullRequest> {
        let pr: PullRequest = send(self.client.get(&self.api).bearer_auth(&self.token)).await?;
        if !pr.html_url.eq_ignore_ascii_case(url) || !valid_sha(&pr.head.sha) {
            return Err(AppError::Provider(
                "GitHub returned an unexpected pull request.".into(),
            ));
        }
        Ok(pr)
    }

    fn merge_request(&self, pr: &PullRequest, reviewed: &MergeRequest) -> Result<RequestBuilder> {
        if pr.base.name != reviewed.base {
            return Err(AppError::Conflict(
                "The target branch changed. Review the pull request again.".into(),
            ));
        }
        if !valid_sha(&reviewed.sha) || pr.head.sha != reviewed.sha {
            return Err(AppError::Conflict(
                "Review the latest pull request commit before merging.".into(),
            ));
        }
        if pr.state != "open"
            || pr.merged
            || pr.draft
            || pr.mergeable != Some(true)
            || pr.mergeable_state != "clean"
        {
            return Err(AppError::Conflict(
                "GitHub has not marked this pull request ready to merge.".into(),
            ));
        }
        // GitHub checks sha atomically, including pushes after our GET.
        Ok(self
            .client
            .put(format!("{}/merge", self.api))
            .bearer_auth(&self.token)
            .json(&json!({"sha": reviewed.sha, "merge_method": reviewed.method})))
    }
}

/// The statuses of every pull request linked to a task, as of the last refresh.
pub async fn statuses(State(state): State<AppState>) -> Json<TrackedView> {
    Json(state.github.tracked())
}

pub async fn inspect(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Query(query): Query<InspectQuery>,
) -> Result<Json<PullDetail>> {
    let (pull, api) = linked(&state, &id, &query.url).await?;
    let detail = pulls::detail(&api, &pull).await?;
    if detail.merged {
        rushdino_agent::task_evidence::merged(&state.pool(), &id, &query.url).await?;
    }
    Ok(Json(detail))
}

pub async fn merge(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(reviewed): Json<MergeRequest>,
) -> Result<Json<Value>> {
    let (pull, api) = linked(&state, &id, &reviewed.url).await?;
    let github = GitHub::new(&api, &pull);
    let pr = github.fetch(&reviewed.url).await?;
    let request = github.merge_request(&pr, &reviewed)?;
    // The task may have been edited or deleted while GitHub was responding.
    let evidence = rushdino_agent::task_evidence::urls(&state.pool(), &id).await?;
    linked_pull(&reviewed.url, &evidence)?;
    let result: MergeResult = send(request).await?;
    if !result.merged {
        return Err(AppError::Conflict(
            "GitHub did not merge this pull request.".into(),
        ));
    }
    let recorded = rushdino_agent::task_evidence::merged(&state.pool(), &id, &reviewed.url).await;
    if let Err(error) = &recorded {
        tracing::warn!(task_id = %id, %error, "GitHub merge succeeded but evidence could not be updated");
    }
    let sha = result.sha.filter(|s| valid_sha(s)).ok_or_else(|| {
        AppError::Provider(
            "GitHub reported a merge without a valid commit. Refresh before continuing.".into(),
        )
    })?;
    let body = format!(
        "Operator merged {} via {}. Reviewed {}. Result {}.",
        reviewed.url,
        json!(reviewed.method),
        reviewed.sha,
        sha
    );
    // The external action has succeeded. Don't turn a local audit failure into a retry.
    let note = BotTaskStore::new(state.pool())
        .add_note(&id, "system", &body)
        .await;
    if let Err(error) = &note {
        tracing::warn!(task_id = %id, %sha, %error, "GitHub merge succeeded but task event could not be saved");
    }
    state.github.refresh_soon(state.pool());
    Ok(Json(
        json!({"merged": true, "sha": sha, "noteSaved": note.is_ok(), "evidenceSaved": recorded.is_ok()}),
    ))
}

/// `body` with the operator's words quoted after it, short enough for a task note.
fn with_quote(body: String, words: Option<&str>) -> String {
    let Some(words) = words.map(str::trim).filter(|words| !words.is_empty()) else {
        return body;
    };
    let mut quote: String = words.chars().take(QUOTE_MAX_CHARS).collect();
    if words.chars().count() > QUOTE_MAX_CHARS {
        quote.push('…');
    }
    format!("{body}\n\n{quote}")
}

/// Records a done action in the task's history and refreshes the board's statuses. GitHub has
/// already acted, so a history that cannot be saved is reported, not retried.
async fn done(state: &AppState, id: &str, note: &str) -> Json<Value> {
    let saved = BotTaskStore::new(state.pool())
        .add_note(id, "system", note)
        .await;
    if let Err(error) = &saved {
        tracing::warn!(task_id = %id, %error, "GitHub action succeeded but task event could not be saved");
    }
    state.github.refresh_soon(state.pool());
    Json(json!({"ok": true, "noteSaved": saved.is_ok()}))
}

pub async fn review(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<ReviewRequest>,
) -> Result<Json<Value>> {
    let (pull, api) = linked(&state, &id, &request.url).await?;
    actions::review(
        &api,
        &pull,
        &request.sha,
        request.event,
        request.body.as_deref(),
    )
    .await?;
    let note = format!(
        "Operator {} {} at {}.",
        request.event.verb(),
        request.url,
        request.sha
    );
    Ok(done(&state, &id, &with_quote(note, request.body.as_deref())).await)
}

pub async fn comment(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<CommentRequest>,
) -> Result<Json<Value>> {
    let (pull, api) = linked(&state, &id, &request.url).await?;
    actions::comment(&api, &pull, &request.body).await?;
    let note = format!("Operator commented on {}.", request.url);
    Ok(done(&state, &id, &with_quote(note, Some(&request.body))).await)
}

pub async fn ready(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<ReadyRequest>,
) -> Result<Json<Value>> {
    let (pull, api) = linked(&state, &id, &request.url).await?;
    actions::ready(&api, &pull).await?;
    let note = format!("Operator marked {} ready for review.", request.url);
    Ok(done(&state, &id, &note).await)
}

pub async fn update_branch(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<UpdateBranchRequest>,
) -> Result<Json<Value>> {
    let (pull, api) = linked(&state, &id, &request.url).await?;
    actions::update_branch(&api, &pull, &request.sha).await?;
    let note = format!(
        "Operator updated the branch of {} with its base, from {}.",
        request.url, request.sha
    );
    Ok(done(&state, &id, &note).await)
}

#[cfg(test)]
mod tests;
