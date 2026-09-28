use std::path::{Path, PathBuf};

use rushdino_common::{
    provider_failure::{ProviderErrorKind, ProviderFailure},
    AppConfig, AppError, Result,
};
use tokio::sync::Mutex;

use crate::{codex_images, codex_oauth::CodexOAuthSource, coding_agents::CodingAgentProbe};

pub(crate) struct CodexImageService {
    config_path: PathBuf,
    oauth: CodexOAuthSource,
    active: Mutex<()>,
}

impl CodexImageService {
    pub fn new(config_path: PathBuf, credentials_path: PathBuf) -> Self {
        Self {
            config_path: config_path.clone(),
            oauth: CodexOAuthSource::new(config_path, credentials_path),
            active: Mutex::new(()),
        }
    }

    pub async fn available(&self) -> Result<bool> {
        Ok(cfg!(target_os = "macos") && self.oauth.has_connected_profile("image generation")?)
    }

    pub async fn generate(
        &self,
        probe: &CodingAgentProbe,
        request: rushdino_agent::system_broker::ImageGenerationRequest,
    ) -> Result<Vec<u8>> {
        if !cfg!(target_os = "macos") {
            return Err(unavailable(
                "Codex image generation requires macOS process confinement",
            ));
        }
        let _active = self.active.lock().await;
        let auth = self.oauth.auth("image generation").await?;
        let config = AppConfig::load_from_path(&self.config_path)?;
        let configured = CodingAgentProbe::from_config(&config.coding_agents);
        let binary = configured.locate("codex").or_else(|| probe.locate("codex"))
            .ok_or_else(|| unavailable("Codex CLI is required for OpenAI OAuth image generation. Install Codex CLI, then retry."))?;
        codex_images::generate(
            Path::new(&binary),
            auth,
            &request.prompt,
            &request.resolution,
            request.aspect_ratio.as_deref(),
        )
        .await
    }
}

fn unavailable(message: &str) -> AppError {
    AppError::ProviderFailed(ProviderFailure {
        kind: ProviderErrorKind::Unavailable,
        http_status: None,
        message: message.into(),
    })
}
