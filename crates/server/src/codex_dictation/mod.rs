#[cfg(target_os = "macos")]
mod process;
#[cfg(target_os = "macos")]
mod protocol;

use std::path::Path;

use tokio::sync::mpsc;

use crate::codex_oauth::CodexOAuthSource;
use rushdino_common::{
    provider_failure::{ProviderErrorKind, ProviderFailure},
    AppConfig, AppError, Result,
};

#[cfg(target_os = "macos")]
const MAX_TEXT_BYTES: usize = 64 * 1024;

pub(crate) enum DictationCommand {
    Finish,
    Cancel,
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) enum DictationEvent {
    Answer { sdp: String },
    Transcript { text: String, is_final: bool },
    Finished,
}

pub(crate) async fn available(config_path: &Path, credentials_path: &Path) -> Result<bool> {
    if !cfg!(target_os = "macos") {
        return Ok(false);
    }
    let config = AppConfig::load_from_path(config_path)?;
    let source = CodexOAuthSource::new(config_path.to_path_buf(), credentials_path.to_path_buf());
    if !source.has_connected_profile("dictation")?
        || !Path::new(rushdino_security::confinement::SANDBOX_EXEC).is_file()
    {
        return Ok(false);
    }
    let probe = crate::coding_agents::CodingAgentProbe::from_config(&config.coding_agents);
    Ok(probe
        .locate("codex")
        .is_some_and(|binary| binary.canonicalize().is_ok_and(|path| path.is_file())))
}

pub(crate) async fn run(
    config_path: &Path,
    credentials_path: &Path,
    sdp: String,
    events: mpsc::Sender<DictationEvent>,
    commands: mpsc::Receiver<DictationCommand>,
) -> Result<()> {
    if sdp.trim().is_empty() || sdp.len() > 64 * 1024 {
        return Err(AppError::Validation(
            "Codex dictation received invalid SDP".into(),
        ));
    }
    if !cfg!(target_os = "macos") {
        return Err(unavailable(
            "Codex dictation requires macOS process confinement",
        ));
    }
    let config = AppConfig::load_from_path(config_path)?;
    let probe = crate::coding_agents::CodingAgentProbe::from_config(&config.coding_agents);
    let binary = probe
        .locate("codex")
        .ok_or_else(|| unavailable("Install Codex CLI to use dictation"))?;
    let source = CodexOAuthSource::new(config_path.to_path_buf(), credentials_path.to_path_buf());
    let auth = source.auth("dictation").await?;
    #[cfg(target_os = "macos")]
    {
        process::run(&binary, auth, sdp, events, commands).await
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (binary, auth, sdp, events, commands);
        Err(unavailable(
            "Codex dictation requires macOS process confinement",
        ))
    }
}

fn unavailable(message: &str) -> AppError {
    AppError::ProviderFailed(ProviderFailure {
        kind: ProviderErrorKind::Unavailable,
        http_status: None,
        message: message.to_owned(),
    })
}
