//! Mount only on the signed operator API. Task evidence is untrusted, including
//! links written by bots. Never use an evidence URL as a request destination.
use std::time::Duration;

use axum::{
    extract::{Path, Query, State},
    Json,
};
use reqwest::{Client, RequestBuilder, StatusCode};
use rushdino_agent::BotTaskStore;
use rushdino_common::{AppError, Result};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};

use crate::state::AppState;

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

#[derive(Deserialize)]
struct Branch {
    #[serde(rename = "ref")]
    name: String,
    sha: String,
}

#[derive(Deserialize)]
struct PullRequest {
    html_url: String,
    number: u64,
    title: String,
    state: String,
    base: Branch,
    head: Branch,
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

fn endpoint(url: &str, evidence: &[String]) -> Result<String> {
    let invalid = || AppError::Validation("Expected a GitHub pull request URL.".into());
    let mut path = url
        .strip_prefix("https://github.com/")
        .ok_or_else(invalid)?
        .split('/');
    let (Some(owner), Some(repo), Some("pull"), Some(number), None) = (
        path.next(),
        path.next(),
        path.next(),
        path.next(),
        path.next(),
    ) else {
        return Err(invalid());
    };
    if owner.is_empty()
        || !owner
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        || matches!(repo, "" | "." | "..")
        || !repo
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b))
        || !number.bytes().all(|b| b.is_ascii_digit())
        || number.starts_with('0')
        || number.parse::<u64>().is_err()
    {
        return Err(invalid());
    }
    if !evidence.iter().any(|link| link == url) {
        return Err(AppError::forbidden(
            "unlinked_pull_request",
            "This pull request is not linked to the task.",
        ));
    }
    Ok(format!(
        "https://api.github.com/repos/{owner}/{repo}/pulls/{number}"
    ))
}

fn valid_sha(sha: &str) -> bool {
    sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit())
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
            "github_denied", "GitHub denied access. Check token permissions and rate limits.",
        )),
        StatusCode::NOT_FOUND => Err(AppError::NotFound("Pull request not found or inaccessible.".into())),
        StatusCode::CONFLICT | StatusCode::METHOD_NOT_ALLOWED | StatusCode::UNPROCESSABLE_ENTITY =>
            Err(AppError::Conflict("GitHub declined the merge. Refresh and check the head, repository rules and merge method.".into())),
        _ => Err(AppError::Provider("Unexpected GitHub response. Refresh the pull request before retrying.".into())),
    }
}

struct GitHub {
    client: Client,
    api: String,
    token: String,
}

impl GitHub {
    async fn linked(state: &AppState, id: &str, url: &str) -> Result<Self> {
        let evidence = rushdino_agent::task_evidence::urls(&state.pool(), id).await?;
        let api = endpoint(url, &evidence)?;
        let token = std::env::var("RUSHDINO_GITHUB_TOKEN")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| {
                AppError::Validation(
                    "Set RUSHDINO_GITHUB_TOKEN on the server to review pull requests.".into(),
                )
            })?;
        let client = Self::client_builder()
            .https_only(true)
            .build()
            .map_err(unavailable)?;
        Ok(Self { client, api, token })
    }

    fn client_builder() -> reqwest::ClientBuilder {
        Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .user_agent("RushDino")
            .timeout(Duration::from_secs(15))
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

pub async fn inspect(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Query(query): Query<InspectQuery>,
) -> Result<Json<Value>> {
    let github = GitHub::linked(&state, &id, &query.url).await?;
    let pr = github.fetch(&query.url).await?;
    if pr.merged {
        rushdino_agent::task_evidence::merged(&state.pool(), &id, &query.url).await?;
    }
    Ok(Json(json!({
        "url": query.url, "number": pr.number, "title": pr.title, "state": pr.state,
        "base": pr.base.name, "head": pr.head.name, "sha": pr.head.sha,
        "merged": pr.merged, "draft": pr.draft, "mergeable": pr.mergeable,
        "mergeableState": pr.mergeable_state,
    })))
}

pub async fn merge(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(reviewed): Json<MergeRequest>,
) -> Result<Json<Value>> {
    let github = GitHub::linked(&state, &id, &reviewed.url).await?;
    let pr = github.fetch(&reviewed.url).await?;
    let request = github.merge_request(&pr, &reviewed)?;
    // The task may have been edited or deleted while GitHub was responding.
    let evidence = rushdino_agent::task_evidence::urls(&state.pool(), &id).await?;
    endpoint(&reviewed.url, &evidence)?;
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
    Ok(Json(
        json!({"merged": true, "sha": sha, "noteSaved": note.is_ok(), "evidenceSaved": recorded.is_ok()}),
    ))
}

#[cfg(test)]
mod tests;
