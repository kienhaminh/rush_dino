//! Explicit feedback on one assistant response: 👍/👎 and an optional correction, stored as a
//! `user` Observation in the conversation's scope (ADR 0035).
use axum::{
    extract::{Path, State},
    Extension, Json,
};
use rushdino_agent::{
    conversation::ConversationManager,
    observations::{
        Evidence, NewObservation, Observation, ObservationKind, ObservationStore, Provenance,
    },
};
use rushdino_common::{
    models::{Role, LOCAL_CONVERSATION_OWNER_ID},
    AppError, Result,
};
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::{
    orchestration::{AuthenticatedOperator, PilotApiError},
    state::AppState,
};

const MAX_CORRECTION_CHARS: usize = 4000;

#[derive(Deserialize)]
pub struct FeedbackPath {
    conversation_id: String,
    message_id: String,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Rating {
    Up,
    Down,
}

impl Rating {
    fn signal(self) -> &'static str {
        match self {
            Self::Up => "thumbs_up",
            Self::Down => "thumbs_down",
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FeedbackRequest {
    rating: Option<Rating>,
    correction: Option<String>,
}

pub async fn submit(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Path(path): Path<FeedbackPath>,
    Json(request): Json<FeedbackRequest>,
) -> std::result::Result<Json<Observation>, PilotApiError> {
    state.orchestration.owner(principal)?;
    Ok(Json(record(&state, &path, request).await?))
}

async fn record(
    state: &AppState,
    path: &FeedbackPath,
    request: FeedbackRequest,
) -> Result<Observation> {
    let correction = request.correction.as_deref().map(split_quotes);
    if let Some(text) = &request.correction {
        if text.chars().count() > MAX_CORRECTION_CHARS {
            return Err(AppError::Validation(format!(
                "A correction can be at most {MAX_CORRECTION_CHARS} characters."
            )));
        }
        if text.trim().is_empty() {
            return Err(AppError::Validation("The correction is empty.".into()));
        }
    }
    let own_words = correction
        .as_ref()
        .map(|(own, _)| own.clone())
        .filter(|own| !own.is_empty());
    let content = match (request.rating, &own_words) {
        (_, Some(own)) => own.clone(),
        (Some(Rating::Up), None) => "The user rated this response 👍.".to_owned(),
        (Some(Rating::Down), None) => "The user rated this response 👎.".to_owned(),
        (None, None) => {
            return Err(AppError::Validation(
                "Send a rating (up or down) or a correction.".into(),
            ))
        }
    };
    let conversations = ConversationManager::new(state.pool());
    let conversation = conversations
        .get_owned_conversation(LOCAL_CONVERSATION_OWNER_ID, &path.conversation_id)
        .await?;
    let message = conversations
        .get_owned_message(
            LOCAL_CONVERSATION_OWNER_ID,
            &path.conversation_id,
            &path.message_id,
        )
        .await?;
    if message.role != Role::Assistant {
        return Err(AppError::NotFound("response not found".into()));
    }
    // A Project's acknowledgment or result shown in an operator conversation belongs to that
    // Project, as the conversation view attributes it.
    let project_id = match sqlx::query_scalar::<_, String>(
        "SELECT project_id FROM runtime_run_projects WHERE origin_conversation_id=?1 \
         AND ?2 IN ('project-ack-' || run_id, 'project-result-' || run_id)",
    )
    .bind(&path.conversation_id)
    .bind(&path.message_id)
    .fetch_optional(state.pool().as_ref())
    .await?
    {
        Some(project) => Some(project),
        None => conversation.project_id,
    };
    let signal = request.rating.map(|rating| rating.signal());
    let correction_text = request.correction.as_deref().unwrap_or("");
    let source_id = format!(
        "feedback:{}:{}:{}",
        path.message_id,
        signal.unwrap_or("-"),
        hex::encode(Sha256::digest(correction_text.as_bytes()))
    );
    ObservationStore::new(state.pool())
        .append(NewObservation {
            source_id,
            project_id,
            provenance: Provenance::User,
            kind: if own_words.is_some() {
                ObservationKind::Correction
            } else {
                ObservationKind::Feedback
            },
            signal: signal.map(str::to_owned),
            content,
            evidence: Evidence {
                conversation_id: Some(path.conversation_id.clone()),
                message_id: Some(path.message_id.clone()),
                third_party_quotes: correction.map(|(_, quotes)| quotes).unwrap_or_default(),
                ..Evidence::default()
            },
        })
        .await
}

/// Splits a correction into the user's own words and the `>` lines quoting someone else.
fn split_quotes(text: &str) -> (String, Vec<String>) {
    let mut own = Vec::new();
    let mut quotes = Vec::new();
    for line in text.lines() {
        match line.trim_start().strip_prefix('>') {
            Some(quoted) if !quoted.trim().is_empty() => quotes.push(quoted.trim().to_owned()),
            Some(_) => {}
            None => own.push(line),
        }
    }
    (own.join("\n").trim().to_owned(), quotes)
}
