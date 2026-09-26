//! Promoting a winning Variant to the live configuration (ADR 0004, ADR 0007).
use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use serde::Serialize;
use tokio::sync::Mutex;

use rushdino_agent::{
    experiments::promotion::{Promotion, PromotionStatus, Tier},
    revert_files,
};
use rushdino_common::{AppConfig, Result};

use crate::state::AppState;

/// Serialises writes to the live configuration.
static LIVE_CONFIG: Mutex<()> = Mutex::const_new(());

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PromotionOutcome {
    #[serde(flatten)]
    pub promotion: Promotion,
    /// Digest of the prompt snapshot new conversations bind now.
    pub live_digest: String,
}

async fn outcome(state: &AppState, promotion: Promotion) -> Result<Json<PromotionOutcome>> {
    Ok(Json(PromotionOutcome {
        promotion,
        live_digest: state.engine()?.live_prompt_digest().await,
    }))
}

/// Writes the promotion's changes, reloads the runtime and records the
/// digests on either side. New turns pick the change up at their next Epoch
/// boundary.
async fn apply(state: &AppState, promotion: &Promotion) -> Result<Promotion> {
    let engine = state.engine()?;
    let before = engine.live_prompt_digest().await;
    let files = engine.write_promotion(&promotion.changes, &state.config_path)?;
    if let Err(error) = engine
        .trials()
        .mark_promotion_applied(&promotion.id, &files, &before)
        .await
    {
        revert_files(&files)?;
        return Err(error);
    }
    crate::refresh_engine_provider(state).await?;
    let engine = state.engine()?;
    let after = engine.live_prompt_digest().await;
    engine
        .trials()
        .set_promotion_digest_after(&promotion.id, &after)
        .await?;
    engine.trials().promotion(&promotion.id).await
}

/// `POST /api/experiments/:id/variants/:variant_id/promote`: low-risk changes
/// apply at once; anything high-risk waits for approval.
pub async fn promote_variant(
    Path((id, variant_id)): Path<(String, String)>,
    State(state): State<AppState>,
) -> Result<(StatusCode, Json<PromotionOutcome>)> {
    let _guard = LIVE_CONFIG.lock().await;
    let config = AppConfig::load_from_path(&state.config_path)?;
    let mut promotion = state
        .engine()?
        .plan_promotion(&id, &variant_id, &config)
        .await?;
    if promotion.tier == Tier::Low {
        promotion = apply(&state, &promotion).await?;
    }
    let status = match promotion.status {
        PromotionStatus::Pending => StatusCode::ACCEPTED,
        _ => StatusCode::CREATED,
    };
    Ok((status, outcome(&state, promotion).await?))
}

/// `GET /api/promotions`: the changelog and pending approvals, newest first.
pub async fn list_promotions(State(state): State<AppState>) -> Result<Json<Vec<Promotion>>> {
    Ok(Json(state.engine()?.trials().promotions().await?))
}

pub async fn get_promotion(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<PromotionOutcome>> {
    let promotion = state.engine()?.trials().promotion(&id).await?;
    outcome(&state, promotion).await
}

pub async fn approve_promotion(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<PromotionOutcome>> {
    let _guard = LIVE_CONFIG.lock().await;
    let promotion = state.engine()?.pending_promotion(&id).await?;
    let promotion = apply(&state, &promotion).await?;
    outcome(&state, promotion).await
}

pub async fn reject_promotion(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<PromotionOutcome>> {
    let engine = state.engine()?;
    engine.trials().mark_promotion_rejected(&id).await?;
    let promotion = engine.trials().promotion(&id).await?;
    outcome(&state, promotion).await
}

/// Restores every file the promotion wrote, refusing when any changed since.
pub async fn revert_promotion(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<PromotionOutcome>> {
    let _guard = LIVE_CONFIG.lock().await;
    state.engine()?.revert_promotion(&id).await?;
    crate::refresh_engine_provider(&state).await?;
    let promotion = state.engine()?.trials().promotion(&id).await?;
    outcome(&state, promotion).await
}
