#[cfg(target_os = "macos")]
mod artifact;
#[cfg(target_os = "macos")]
mod protocol;
#[cfg(target_os = "macos")]
mod worker;

use rushdino_agent::system_broker::ImageGenerationRequest;
use rushdino_common::{
    provider_failure::{ProviderErrorKind, ProviderFailure},
    AppError, Result,
};
use std::path::Path;

pub async fn generate(
    binary: &Path,
    auth_cache: &Path,
    request: &ImageGenerationRequest,
) -> Result<Vec<u8>> {
    #[cfg(target_os = "macos")]
    {
        worker::generate(binary, auth_cache, request).await
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (binary, auth_cache, request);
        Err(unavailable("requires macOS process confinement"))
    }
}

#[cfg(target_os = "macos")]
fn error(message: &str) -> AppError {
    AppError::Agent(format!("Antigravity image generation {message}"))
}

pub(super) fn unavailable(message: &str) -> AppError {
    AppError::ProviderFailed(ProviderFailure {
        kind: ProviderErrorKind::Unavailable,
        http_status: None,
        message: format!("Antigravity image generation {message}"),
    })
}

#[cfg(target_os = "macos")]
fn remote_error(message: &str) -> AppError {
    let text = message.to_ascii_lowercase();
    if ["quota", "resource_exhausted", "rate limit", "429"]
        .iter()
        .any(|s| text.contains(s))
    {
        AppError::ProviderFailed(ProviderFailure {
            kind: ProviderErrorKind::RateLimited,
            http_status: Some(429),
            message: "Antigravity image generation quota exhausted; check your Antigravity account limits".into(),
        })
    } else if ["auth", "token", "sign in", "unauthenticated", "401"]
        .iter()
        .any(|s| text.contains(s))
    {
        AppError::ProviderFailed(ProviderFailure {
            kind: ProviderErrorKind::Rejected,
            http_status: Some(401),
            message: "Antigravity image generation authentication required; sign in with Google in Antigravity CLI and retry".into(),
        })
    } else if ["network", "certificate", "connection", "dns"]
        .iter()
        .any(|s| text.contains(s))
    {
        error("network request failed; check connectivity and retry")
    } else {
        error("failed; check Antigravity CLI and retry")
    }
}
