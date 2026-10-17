//! Explicit feedback on one assistant response: 👍/👎 and an optional correction, stored as a
//! `user` Observation in the response's scope, and reports that the client displayed a
//! response, which lets silence after it count as acceptance (ADR 0035).
use axum::{
    extract::{Path, State},
    Extension, Json,
};
use rushdino_agent::{
    conversation::ConversationManager,
    observations::{
        self, Evidence, NewObservation, Observation, ObservationKind, ObservationStore, Provenance,
    },
};
use rushdino_common::{
    models::{Role, LOCAL_CONVERSATION_OWNER_ID},
    AppError, Result,
};
use serde::Deserialize;
use serde_json::{json, Value};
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
    let correction = request
        .correction
        .as_deref()
        .map(observations::split_quotes);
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
        (None, None) if correction.is_some() => {
            return Err(AppError::Validation(
                "The correction contains only quoted text; add your own words or a rating.".into(),
            ))
        }
        (None, None) => {
            return Err(AppError::Validation(
                "Send a rating (up or down) or a correction.".into(),
            ))
        }
    };
    assistant_message(state, path).await?;
    let project_id = observations::response_scope(
        state.pool().as_ref(),
        &path.conversation_id,
        &path.message_id,
    )
    .await?;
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

/// Records that the desktop client displayed this response. Repeated reports keep the first.
pub async fn seen(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Path(path): Path<FeedbackPath>,
) -> std::result::Result<Json<Value>, PilotApiError> {
    state.orchestration.owner(principal)?;
    assistant_message(&state, &path).await?;
    sqlx::query(
        "INSERT OR IGNORE INTO output_seen (message_id, conversation_id, channel, seen_at) \
         VALUES (?1, ?2, 'desktop', ?3)",
    )
    .bind(&path.message_id)
    .bind(&path.conversation_id)
    .bind(chrono::Utc::now().to_rfc3339())
    .execute(state.pool().as_ref())
    .await
    .map_err(AppError::from)?;
    Ok(Json(json!({"messageId": path.message_id, "seen": true})))
}

/// Ensures `path` names an assistant response in an operator conversation.
async fn assistant_message(state: &AppState, path: &FeedbackPath) -> Result<()> {
    let conversations = ConversationManager::new(state.pool());
    conversations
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
    Ok(())
}
