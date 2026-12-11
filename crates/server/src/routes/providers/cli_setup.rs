//! Installing and signing in to coding agent CLIs on the server's machine from a desktop on
//! another machine. Domain logic lives in `crate::cli_setup`.
use std::{future::Future, time::Duration};

use axum::{
    extract::{Path, State},
    Json,
};
use rushdino_common::{AppError, Result};

use crate::{
    cli_setup::{self, Job, SendCodeBody, SetupKind, SetupView},
    local_cli::LocalCliProbe,
    state::AppState,
};

/// Folder in the runtime home where install scripts wait while they run.
const SCRATCH_DIR: &str = "cli-setup";

pub async fn install(
    State(state): State<AppState>,
    Path(cli): Path<String>,
) -> Result<Json<SetupView>> {
    let recipe = cli_setup::recipe(&cli)?;
    if cfg!(windows) {
        return Err(AppError::Validation(format!(
            "Install {} from a terminal on the server",
            recipe.name
        )));
    }
    let config = state.config();
    let probe = LocalCliProbe::from_config(&config.local_clis);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(120))
        .build()
        .map_err(|e| AppError::Agent(format!("installer download: {e}")))?;
    let (url, shell) = recipe.installer;
    let job = Job::Install {
        url: url.to_owned(),
        shell: shell.to_owned(),
        binary: recipe.binary,
        client,
        home: probe.home.clone(),
        scratch: config.data_dir.join(SCRATCH_DIR),
        probe,
    };
    let view = state
        .cli_setup
        .start(recipe.id, SetupKind::Install, job, forget_probe(&state))?;
    Ok(Json(view))
}

pub async fn sign_in(
    State(state): State<AppState>,
    Path(cli): Path<String>,
) -> Result<Json<SetupView>> {
    let recipe = cli_setup::recipe(&cli)?;
    let Some(sign_in) = recipe.sign_in.as_ref() else {
        return Err(AppError::Validation(format!(
            "Sign in to {} from a terminal on the server",
            recipe.name
        )));
    };
    let config = state.config();
    let probe = LocalCliProbe::from_config(&config.local_clis);
    let program = probe.locate(recipe.binary).ok_or_else(|| {
        AppError::Validation(format!("{} is not installed on the server", recipe.binary))
    })?;
    let job = Job::SignIn {
        program,
        args: sign_in.args.iter().map(|arg| (*arg).to_owned()).collect(),
        home: probe.home.clone(),
        asks_for_code: sign_in.asks_for_code,
    };
    let view = state
        .cli_setup
        .start(recipe.id, SetupKind::SignIn, job, forget_probe(&state))?;
    Ok(Json(view))
}

pub async fn session(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<SetupView>> {
    Ok(Json(state.cli_setup.get(&id)?))
}

pub async fn send_code(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SendCodeBody>,
) -> Result<Json<SetupView>> {
    Ok(Json(state.cli_setup.send_code(&id, &body.code)?))
}

pub async fn cancel(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<SetupView>> {
    Ok(Json(state.cli_setup.cancel(&id)?))
}

/// The next capabilities read looks for CLIs again instead of answering from its cache.
fn forget_probe(state: &AppState) -> impl Future<Output = ()> + Send + 'static {
    let runtime = state.runtime.clone();
    async move { runtime.local_cli_cache().clear() }
}
