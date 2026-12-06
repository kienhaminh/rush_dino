use async_trait::async_trait;
use rushdino_agent::{system_broker::ImageGenerationRequest, ImageGenerator};
use rushdino_common::{
    provider_failure::{ProviderErrorKind, ProviderFailure},
    AppError, Result,
};

use super::LocalSystemBroker;

#[async_trait]
impl ImageGenerator for LocalSystemBroker {
    async fn codex_image_available(&self) -> Result<bool> {
        match &self.codex_images {
            Some(service) => service.available().await,
            None => Ok(false),
        }
    }

    async fn generate_codex_image(&self, request: ImageGenerationRequest) -> Result<Vec<u8>> {
        let service = self.codex_images.as_ref().ok_or_else(|| {
            AppError::ProviderFailed(ProviderFailure {
                kind: ProviderErrorKind::Unavailable,
                http_status: None,
                message: "Codex image service is unavailable".into(),
            })
        })?;
        let local_clis = self.live_local_clis()?;
        service.generate(&local_clis, request).await
    }

    async fn generate_antigravity_image(
        &self,
        request: ImageGenerationRequest,
    ) -> Result<Vec<u8>> {
        let _active = self.antigravity_active.lock().await;
        let local_clis = self.live_local_clis()?;
        let binary = local_clis.locate_antigravity().ok_or_else(|| {
            crate::antigravity_images::unavailable(
                "requires installed Antigravity CLI (agy); install it and sign in with Google",
            )
        })?;
        let auth = local_clis
            .home
            .join(".gemini/antigravity-cli/antigravity-oauth-token");
        crate::antigravity_images::generate(&binary, &auth, &request).await
    }
}
