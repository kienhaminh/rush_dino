use super::ImageTool;
use crate::system_broker::ImageGenerationRequest;
use crate::tool_call_metrics::NOT_CONFIGURED;
use rushdino_common::{
    error::RefusalKind,
    provider_failure::{ProviderErrorKind, ProviderFailure},
    AppError, Result,
};

impl ImageTool {
    pub(super) async fn generate_auto(
        &self,
        request: &ImageGenerationRequest,
        filename: &str,
    ) -> Result<String> {
        let mut failures = Vec::new();
        let mut kinds = Vec::new();
        for (provider, name) in [
            ("codex", "Codex"),
            ("antigravity", "Antigravity"),
            ("gemini", "Gemini"),
        ] {
            if provider == "codex" {
                let available = match &self.image_broker {
                    Some(broker) => broker.codex_image_available().await,
                    None => Ok(false),
                };
                match available {
                    Ok(true) => {}
                    Ok(false) => {
                        failures.push("Codex: unavailable".to_owned());
                        continue;
                    }
                    Err(error) => match fallback_reason(&error) {
                        Some(reason) => {
                            failures.push(format!("Codex: {reason}"));
                            kinds.extend(failure_of(&error));
                            continue;
                        }
                        None => return Err(error),
                    },
                }
            }
            if provider == "gemini" && self.api_key().is_none() {
                failures.push("Gemini: GEMINI_API_KEY missing".to_owned());
                continue;
            }
            match self.generate_provider(provider, request, filename).await {
                Ok(mut result) => {
                    if !failures.is_empty() {
                        result.push_str(&format!("\nFallback: {}", failures.join("; ")));
                    }
                    return Ok(result);
                }
                Err(error) => match fallback_reason(&error) {
                    Some(reason) => {
                        tracing::info!(
                            provider,
                            reason,
                            "Image backend unavailable; trying next provider"
                        );
                        failures.push(format!("{name}: {reason}"));
                        kinds.extend(failure_of(&error));
                    }
                    None => return Err(error),
                },
            }
        }
        let message = format!(
            "No image backend succeeded: {}. Connect OpenAI, sign in to Antigravity CLI, or set a Gemini API key in Settings.",
            failures.join("; ")
        );
        Err(exhausted(&kinds, message))
    }

    fn api_key(&self) -> Option<&str> {
        self.api_key
            .as_deref()
            .map(str::trim)
            .filter(|key| !key.is_empty())
    }

    pub(super) async fn generate_provider(
        &self,
        provider: &str,
        request: &ImageGenerationRequest,
        filename: &str,
    ) -> Result<String> {
        if provider == "gemini" {
            let api_key = self.api_key().ok_or_else(|| AppError::Refused {
                kind: RefusalKind::Invalid,
                code: NOT_CONFIGURED,
                message: "GEMINI_API_KEY missing; set the Gemini API key in Settings".into(),
            })?;
            return self
                .generate_gemini(
                    api_key,
                    &request.prompt,
                    &request.resolution,
                    request.aspect_ratio.as_deref(),
                    self.output_path(filename)?,
                )
                .await;
        }
        let broker = self.image_broker.as_ref().ok_or_else(|| {
            AppError::ProviderFailed(ProviderFailure {
                kind: ProviderErrorKind::Unavailable,
                http_status: None,
                message: format!("{provider} image service is unavailable"),
            })
        })?;
        let bytes = if provider == "antigravity" {
            broker.generate_antigravity_image(request.clone()).await?
        } else {
            broker.generate_codex_image(request.clone()).await?
        };
        let output = self.output_path(filename)?;
        tokio::fs::write(&output, bytes).await?;
        if let Some(usage_store) = &self.usage_store {
            usage_store.record(provider, "image_generation", None).await;
        }
        Ok(format!(
            "Provider: {}\nImage saved: {}",
            if provider == "antigravity" {
                "Antigravity (Google sign-in)"
            } else {
                "Codex (OpenAI OAuth)"
            },
            output.display()
        ))
    }
}

fn failure_of(error: &AppError) -> Option<(ProviderErrorKind, Option<u16>)> {
    match error {
        AppError::ProviderFailed(failure) => Some((failure.kind, failure.http_status)),
        _ => None,
    }
}

/// Every backend failed: rate-limited if any was, unavailable if one was
/// reached and failed, otherwise nothing usable is connected.
fn exhausted(kinds: &[(ProviderErrorKind, Option<u16>)], message: String) -> AppError {
    let reached = |(kind, status): &&(ProviderErrorKind, Option<u16>)| match kind {
        ProviderErrorKind::Unavailable => status.is_some(),
        ProviderErrorKind::ConnectFailed
        | ProviderErrorKind::Timeout
        | ProviderErrorKind::StreamError => true,
        _ => false,
    };
    let kind = if kinds
        .iter()
        .any(|(kind, _)| *kind == ProviderErrorKind::RateLimited)
    {
        Some(ProviderErrorKind::RateLimited)
    } else {
        kinds.iter().find(reached).map(|(kind, _)| *kind)
    };
    match kind {
        Some(kind) => AppError::ProviderFailed(ProviderFailure {
            kind,
            http_status: None,
            message,
        }),
        None => AppError::Refused {
            kind: RefusalKind::Invalid,
            code: NOT_CONFIGURED,
            message,
        },
    }
}

fn fallback_reason(error: &AppError) -> Option<&'static str> {
    let AppError::ProviderFailed(failure) = error else {
        return None;
    };
    match failure.kind {
        ProviderErrorKind::Unavailable | ProviderErrorKind::ConnectFailed => Some("unavailable"),
        ProviderErrorKind::RateLimited => Some("quota exhausted"),
        ProviderErrorKind::Rejected if failure.http_status == Some(401) => {
            Some("authentication unavailable")
        }
        _ => None,
    }
}
