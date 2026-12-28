//! Requests to GitHub's API with one token. Answers are read into fixed shapes. Of an error
//! answer only GitHub's own one-line `message` reaches the operator, never headers, URLs or the
//! rest of the body, and a redirect is an error.

use reqwest::StatusCode;
use rushdino_common::{AppError, Result};
use serde_json::Value;

use super::account::{Accounts, Token};

const MESSAGE_MAX_CHARS: usize = 300;

const SIGNED_OUT: &str = "Not signed in to GitHub on the server's machine. Sign in \
     to GitHub from the task, or run `gh auth login` there.";

pub(super) async fn current_user(
    http: &reqwest::Client,
    accounts: &Accounts,
    token: &Token,
) -> Result<Value> {
    let response = http
        .get("https://api.github.com/user")
        .bearer_auth(&token.value)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send()
        .await
        .map_err(|_| {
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
        accounts.rejected(token).await;
    }
    Err(failure(status, &json))
}

fn unexpected() -> AppError {
    AppError::Provider("GitHub answered in an unexpected shape. Try again.".into())
}

/// The error for an answer GitHub refused, with GitHub's own reason where it gave one.
fn failure(status: StatusCode, body: &Value) -> AppError {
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
