//! What a running page of My Space asks of the server: a call to one of the operator's
//! connectors, or an answer from Main's model. The page never sees a credential. The desktop
//! sends only tools the page's own text names, and `act` only for a click it has just seen; what
//! a tool may do is decided here.
use axum::{extract::State, Json};
use rushdino_agent::boundary_review::Review;
use rushdino_common::{AppError, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::state::AppState;

/// The longest question a page may ask.
const MAX_QUESTION: usize = 100_000;

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PageQuestion {
    question: String,
}

/// What the operator last did in the page.
#[derive(Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PageAct {
    /// The words on the control they used.
    control: String,
    /// The text and filled-in fields around it.
    around: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PageCall {
    /// The page's path in My Space.
    page: String,
    /// The connector tool, by the name bots know it.
    tool: String,
    arguments: Value,
    /// Needed for a tool that changes something.
    act: Option<PageAct>,
}

pub async fn ask(
    State(state): State<AppState>,
    Json(body): Json<PageQuestion>,
) -> Result<Json<Value>> {
    let question = body.question.trim();
    if question.is_empty() {
        return Err(AppError::Validation("The question is empty.".into()));
    }
    if question.len() > MAX_QUESTION {
        return Err(AppError::Validation(format!(
            "The question is too long: {} KB of at most {}.",
            question.len() / 1000,
            MAX_QUESTION / 1000
        )));
    }
    let answer = state.engine()?.answer_page(question).await?;
    Ok(Json(json!({ "answer": answer })))
}

pub async fn call(
    State(state): State<AppState>,
    Json(body): Json<PageCall>,
) -> Result<Json<Value>> {
    let tool = state.mcp_manager.tool(&body.tool).ok_or_else(|| {
        AppError::NotFound(format!(
            "No connected service has the tool {}. Services are connected under Settings › Connectors.",
            body.tool
        ))
    })?;
    if !tool.reads_only() {
        let act = body.act.ok_or_else(|| {
            AppError::Validation(format!(
                "{} changes something, so it runs only right after a click in the page.",
                body.tool
            ))
        })?;
        let act = json!({ "page": body.page, "control": act.control, "around": act.around });
        let action = tool.action(&body.arguments)?;
        match state.engine()?.review_page_action(&act, &action).await? {
            Review::Allow => {}
            Review::Deny(reason) if !reason.trim().is_empty() => {
                return Err(AppError::Validation(format!("Not done: {}", reason.trim())));
            }
            Review::Deny(_) | Review::Uncertain => {
                return Err(AppError::Validation(format!(
                    "Not done: it was not clear that the click meant {}. Show what it will do, and to whom, beside the button.",
                    body.tool
                )));
            }
        }
        tracing::info!(tool = %body.tool, page = %body.page, "a page changes something through a connector");
    }
    let result = tool.call_for_page(&body.arguments).await?;
    Ok(Json(json!({ "result": result })))
}
