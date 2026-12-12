//! Settings › Connectors and MCP servers: the operator's MCP servers, their OAuth clients and
//! sign-ins.
use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use rushdino_common::Result;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{
    mcp_connectors::{self, ClientInput, ConnectorPatch, NewConnector},
    routes::common::{DeleteAck, EmptyBody},
    state::AppState,
};

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SignInRequest {
    /// The loopback address the browser returns to, where the desktop listens.
    redirect_uri: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CompleteSignInRequest {
    session_id: String,
    /// The whole URL the browser came back to.
    redirect_url: String,
}

pub async fn presets(State(state): State<AppState>) -> Result<Json<Value>> {
    Ok(Json(json!(mcp_connectors::presets(&state)?)))
}

pub async fn add(
    State(state): State<AppState>,
    Json(body): Json<NewConnector>,
) -> Result<(StatusCode, Json<Value>)> {
    let status = mcp_connectors::add(&state, body).await?;
    Ok((StatusCode::CREATED, Json(json!(status))))
}

pub async fn update(
    State(state): State<AppState>,
    Path(name): Path<String>,
    Json(body): Json<ConnectorPatch>,
) -> Result<Json<Value>> {
    Ok(Json(json!(
        mcp_connectors::update(&state, &name, body).await?
    )))
}

pub async fn remove(
    State(state): State<AppState>,
    Path(name): Path<String>,
) -> Result<Json<DeleteAck>> {
    mcp_connectors::remove(&state, &name).await?;
    Ok(Json(DeleteAck::new(name)))
}

pub async fn set_client(
    State(state): State<AppState>,
    Path(name): Path<String>,
    Json(body): Json<ClientInput>,
) -> Result<Json<Value>> {
    let issuer = mcp_connectors::set_client(&state, &name, body).await?;
    Ok(Json(json!({ "issuer": issuer })))
}

pub async fn sign_in(
    State(state): State<AppState>,
    Path(name): Path<String>,
    Json(body): Json<SignInRequest>,
) -> Result<Json<Value>> {
    Ok(Json(json!(
        mcp_connectors::begin_sign_in(&state, &name, &body.redirect_uri).await?
    )))
}

pub async fn complete_sign_in(
    State(state): State<AppState>,
    Path(name): Path<String>,
    Json(body): Json<CompleteSignInRequest>,
) -> Result<Json<Value>> {
    Ok(Json(json!(
        mcp_connectors::finish_sign_in(&state, &name, &body.session_id, &body.redirect_url).await?
    )))
}

pub async fn sign_out(
    State(state): State<AppState>,
    Path(name): Path<String>,
    Json(_): Json<EmptyBody>,
) -> Result<Json<Value>> {
    Ok(Json(json!(mcp_connectors::sign_out(&state, &name).await?)))
}

/// The operator has looked at the tools that changed since the connector's first listing.
pub async fn tools_reviewed(
    State(state): State<AppState>,
    Path(name): Path<String>,
    Json(_): Json<EmptyBody>,
) -> Result<Json<Value>> {
    Ok(Json(json!(
        mcp_connectors::mark_tools_reviewed(&state, &name).await?
    )))
}
