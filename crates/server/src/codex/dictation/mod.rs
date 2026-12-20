#[cfg(target_os = "macos")]
mod file;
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
    let probe = crate::local_cli::LocalCliProbe::from_config(&config.local_clis);
    Ok(probe
        .locate_codex()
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
    let probe = crate::local_cli::LocalCliProbe::from_config(&config.local_clis);
    let binary = probe
        .locate_codex()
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

pub(crate) async fn transcribe_pcm16_24k(
    config_path: &Path,
    credentials_path: &Path,
    pcm16_24k: &[u8],
) -> Result<String> {
    if !cfg!(target_os = "macos") {
        return Err(unavailable(
            "Codex audio transcription requires macOS process confinement",
        ));
    }
    let config = AppConfig::load_from_path(config_path)?;
    let probe = crate::local_cli::LocalCliProbe::from_config(&config.local_clis);
    let binary = probe
        .locate_codex()
        .ok_or_else(|| unavailable("Install Codex CLI to transcribe audio"))?;
    let source = CodexOAuthSource::new(config_path.to_path_buf(), credentials_path.to_path_buf());
    let auth = source.auth("audio transcription").await?;
    #[cfg(target_os = "macos")]
    {
        file::transcribe_pcm16_24k(
            &binary,
            auth,
            pcm16_24k,
            #[cfg(feature = "test-support")]
            None,
        )
        .await
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (binary, auth, pcm16_24k);
        Err(unavailable(
            "Codex audio transcription requires macOS process confinement",
        ))
    }
}

#[cfg(all(target_os = "macos", feature = "test-support"))]
pub async fn transcribe_pcm16_24k_with_binary(
    binary: &Path,
    auth: rushdino_auth::codex::CodexOAuthAuth,
    pcm16_24k: &[u8],
    scratch_in: Option<std::path::PathBuf>,
) -> Result<String> {
    file::transcribe_pcm16_24k(binary, auth, pcm16_24k, scratch_in).await
}

fn unavailable(message: &str) -> AppError {
    AppError::ProviderFailed(ProviderFailure {
        kind: ProviderErrorKind::Unavailable,
        http_status: None,
        message: message.to_owned(),
    })
}
