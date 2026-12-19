//! Requests to GitHub's API with one token. Answers are read into fixed shapes. Of an error
//! answer only GitHub's own one-line `message` reaches the operator, never headers, URLs or the
//! rest of the body, and a redirect is an error.

use std::sync::Arc;

use reqwest::{Method, StatusCode};
use rushdino_common::{AppError, Result};
use serde::{de::DeserializeOwned, Deserialize};
use serde_json::Value;

use super::account::{Accounts, Token};

pub(crate) const API: &str = "https://api.github.com";
const MESSAGE_MAX_CHARS: usize = 300;

pub(crate) const SIGNED_OUT: &str = "Sign in to GitHub on the server's machine: run `gh auth \
     login` there, or add the GitHub connector in Settings › Connectors.";

pub(crate) fn signed_out() -> AppError {
    AppError::forbidden("github_signed_out", SIGNED_OUT)
}

/// A pull request named by its page, `https://github.com/<owner>/<repo>/pull/<number>`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PullRef {
    pub owner: String,
    pub repo: String,
    pub number: u64,
}

impl PullRef {
    /// Only the exact page form: no other host, query, fragment, extra segment or escaped
    /// character, so the API path built from it is the one the link names.
    pub fn parse(url: &str) -> Option<Self> {
        let mut path = url.strip_prefix("https://github.com/")?.split('/');
        let (Some(owner), Some(repo), Some("pull"), Some(number), None) = (
            path.next(),
            path.next(),
            path.next(),
            path.next(),
            path.next(),
        ) else {
            return None;
        };
        let owner_ok = !owner.is_empty()
            && owner
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-');
        let repo_ok = !matches!(repo, "" | "." | "..")
            && repo
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b));
        let number_ok = number.bytes().all(|b| b.is_ascii_digit()) && !number.starts_with('0');
        let number = number.parse::<u64>().ok().filter(|_| number_ok)?;
        (owner_ok && repo_ok).then(|| Self {
            owner: owner.to_owned(),
            repo: repo.to_owned(),
            number,
        })
    }

    /// `owner/repo#number`, for notes.
    pub fn label(&self) -> String {
        format!("{}/{}#{}", self.owner, self.repo, self.number)
    }

    pub fn rest_path(&self) -> String {
        format!("/repos/{}/{}/pulls/{}", self.owner, self.repo, self.number)
    }

    pub fn issue_path(&self) -> String {
        format!("/repos/{}/{}/issues/{}", self.owner, self.repo, self.number)
    }
}

/// GitHub's API, as the account behind one token.
pub struct GithubApi {
    pub(crate) http: reqwest::Client,
    pub(crate) base: String,
    pub(crate) token: Token,
    pub(crate) accounts: Arc<Accounts>,
}

#[derive(Deserialize)]
struct GraphqlAnswer<T> {
    data: Option<T>,
    #[serde(default)]
    errors: Vec<GraphqlError>,
}

#[derive(Deserialize)]
struct GraphqlError {
    #[serde(default)]
    message: String,
}

impl GithubApi {
    /// Runs a GraphQL query. Parts GitHub could not answer (a repository the account cannot
    /// see) come back as nulls in `T`; only an answer with no data at all is an error.
    pub async fn graphql<T: DeserializeOwned>(&self, query: &str, variables: Value) -> Result<T> {
        let answer: GraphqlAnswer<T> = self.graphql_answer(query, variables).await?;
        match answer.data {
            Some(data) => Ok(data),
            None => Err(graphql_failure(&answer.errors)),
        }
    }

    /// Runs a GraphQL mutation: any error GitHub reports fails it, with GitHub's reason.
    pub async fn mutate<T: DeserializeOwned>(&self, query: &str, variables: Value) -> Result<T> {
        let answer: GraphqlAnswer<T> = self.graphql_answer(query, variables).await?;
        match answer.data {
            Some(data) if answer.errors.is_empty() => Ok(data),
            _ => Err(graphql_failure(&answer.errors)),
        }
    }

    async fn graphql_answer<T: DeserializeOwned>(
        &self,
        query: &str,
        variables: Value,
    ) -> Result<GraphqlAnswer<T>> {
        let body = serde_json::json!({ "query": query, "variables": variables });
        let answer = self.send(Method::POST, "/graphql", Some(&body)).await?;
        serde_json::from_value(answer).map_err(|_| unexpected())
    }

    /// Calls a REST endpoint and returns its JSON answer (`null` for an empty one).
    pub async fn rest(&self, method: Method, path: &str, body: Option<&Value>) -> Result<Value> {
        self.send(method, path, body).await
    }

    async fn send(&self, method: Method, path: &str, body: Option<&Value>) -> Result<Value> {
        let mut request = self
            .http
            .request(method, format!("{}{path}", self.base))
            .bearer_auth(&self.token.value)
            .header(reqwest::header::ACCEPT, "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28");
        if let Some(body) = body {
            request = request.json(body);
        }
        let response = request.send().await.map_err(|_| {
            AppError::Provider("Could not reach GitHub. Check the connection and try again.".into())
        })?;
        let status = response.status();
        let bytes = response.bytes().await.unwrap_or_default();
        let json: Value = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap_or(Value::Null)
        };
        if status.is_success() {
            return Ok(json);
        }
        if status == StatusCode::UNAUTHORIZED {
            self.accounts.rejected(&self.token).await;
        }
        Err(failure(status, &json))
    }
}

fn graphql_failure(errors: &[GraphqlError]) -> AppError {
    match errors.first() {
        Some(error) => AppError::Conflict(format!("GitHub declined: {}", one_line(&error.message))),
        None => AppError::Provider("GitHub answered without data. Try again.".into()),
    }
}

fn unexpected() -> AppError {
    AppError::Provider("GitHub answered in an unexpected shape. Try again.".into())
}

/// The error for an answer GitHub refused, with GitHub's own reason where it gave one.
pub(crate) fn failure(status: StatusCode, body: &Value) -> AppError {
    let reason = reason(body);
    let with_reason = |text: &str| match &reason {
        Some(reason) => format!("{text}: {reason}"),
        None => format!("{text}."),
    };
    match status {
        StatusCode::UNAUTHORIZED => AppError::forbidden(
            "github_signed_out",
            format!("GitHub turned down the sign-in RushDino used. {SIGNED_OUT}"),
        ),
        StatusCode::FORBIDDEN | StatusCode::TOO_MANY_REQUESTS => {
            AppError::forbidden("github_denied", with_reason("GitHub denied this"))
        }
        StatusCode::NOT_FOUND => AppError::NotFound(
            "GitHub did not find this pull request, or this account cannot see it.".into(),
        ),
        StatusCode::METHOD_NOT_ALLOWED
        | StatusCode::CONFLICT
        | StatusCode::UNPROCESSABLE_ENTITY => AppError::Conflict(with_reason("GitHub declined")),
        StatusCode::MOVED_PERMANENTLY | StatusCode::FOUND | StatusCode::TEMPORARY_REDIRECT => {
            unexpected()
        }
        _ => AppError::Provider(format!(
            "GitHub answered {}. Try again in a moment.",
            status.as_u16()
        )),
    }
}

/// GitHub's `message`, and the first of its `errors` (a string or an object with a `message`).
fn reason(body: &Value) -> Option<String> {
    let message = body["message"].as_str().map(one_line);
    let detail = body["errors"].as_array().and_then(|errors| {
        errors.iter().find_map(|error| {
            error
                .as_str()
                .or_else(|| error["message"].as_str())
                .map(one_line)
        })
    });
    match (message, detail) {
        (Some(message), Some(detail)) if !message.is_empty() && message != detail => {
            Some(cap(format!("{message} ({detail})")))
        }
        (_, Some(detail)) if !detail.is_empty() => Some(detail),
        (Some(message), _) if !message.is_empty() => Some(message),
        _ => None,
    }
}

/// One line of plain text: control characters become spaces and runs of space collapse.
fn one_line(text: &str) -> String {
    let flat: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    cap(flat.split_whitespace().collect::<Vec<_>>().join(" "))
}

fn cap(text: String) -> String {
    if text.chars().count() <= MESSAGE_MAX_CHARS {
        return text;
    }
    let cut: String = text.chars().take(MESSAGE_MAX_CHARS).collect();
    format!("{cut}…")
}

#[cfg(test)]
#[path = "client_tests.rs"]
mod tests;
