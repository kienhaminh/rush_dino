pub mod openrouter_oauth;
mod profiles;
pub mod subscription_oauth;

use axum::{
    extract::{Path, Query, State},
    http::HeaderValue,
    response::{IntoResponse, Response},
    Json,
};
use rushdino_common::{config::ProviderProfile, AppError, Result};
use rushdino_providers::types::ModelInfo;
use serde::Deserialize;

use crate::provider_profiles::{build_catalog_models, MODEL_SOURCE_HEADER, REMOTE_VERIFIED_HEADER};
use crate::state::AppState;

pub use profiles::{create_profile, delete_profile, list_profiles, update_profile};
pub use subscription_oauth::{
    connect_profile_oauth_complete, connect_profile_oauth_start, connect_profile_oauth_status,
};

#[derive(Debug, Deserialize)]
pub struct ListModelsQuery {
    #[serde(default)]
    refresh: bool,
}

pub async fn list_provider_models(
    State(state): State<AppState>,
    Path(profile_id): Path<String>,
    Query(query): Query<ListModelsQuery>,
) -> Result<Response> {
    let config = state.config();
    let profile = config
        .profiles
        .iter()
        .find(|p| p.id == profile_id)
        .cloned()
        .ok_or_else(|| AppError::Validation(format!("Profile not found: {profile_id}")))?;
    if let Some(result) = state.catalogs().models(&profile, query.refresh).await? {
        return Ok(catalog_response(result.models, result.source, &profile));
    }
    let models = rushdino_providers::catalog::get_static_models(profile.provider_kind.clone());
    Ok(catalog_response(models, "static_catalog", &profile))
}

fn catalog_response(
    models: Vec<ModelInfo>,
    source: &'static str,
    profile: &ProviderProfile,
) -> Response {
    let models = build_catalog_models(profile, models);
    let mut response = Json(models).into_response();
    response.headers_mut().insert(
        MODEL_SOURCE_HEADER.clone(),
        HeaderValue::from_static(source),
    );
    response.headers_mut().insert(
        REMOTE_VERIFIED_HEADER.clone(),
        HeaderValue::from_static("false"),
    );
    response
}

#[cfg(test)]
#[path = "providers_tests.rs"]
mod tests;
