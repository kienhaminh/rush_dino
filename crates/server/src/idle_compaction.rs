use crate::{
    provider_runtime::{resolve_selected_provider_with_deps, ProviderResolveDeps},
    runtime_state::RuntimeState,
};

/// The server owns this worker and cancels it before shutting down its services.
pub(crate) async fn run_once(runtime: &RuntimeState) {
    let result: rushdino_common::Result<()> = async {
        let config = runtime.config();
        let settings = config.auto_compaction.clone();
        settings.validate()?;
        if !settings.enabled {
            return Ok(());
        }
        let Some(engine) = runtime.engine_opt() else {
            return Ok(());
        };
        let ids: Vec<String> = sqlx::query_scalar(
            "SELECT id FROM conversations WHERE owner_id='local' AND archived_at IS NULL",
        )
        .fetch_all(runtime.pool().as_ref())
        .await?;
        let mut credentials: Option<std::sync::Arc<rushdino_common::CredentialsConfig>> = None;
        for id in ids {
            let Some(engine) = runtime.engine_opt() else {
                break;
            };
            let Some(measured) = engine.idle_compaction_candidate(&id, &settings).await? else {
                continue;
            };
            let credentials = match credentials.as_ref() {
                Some(loaded) => loaded.clone(),
                None => credentials
                    .insert(runtime.config_store().load_credentials_with_env_cached()?)
                    .clone(),
            };
            let mut resolved = None;
            let matching: Vec<_> = config
                .profiles
                .iter()
                .filter(|profile| {
                    crate::provider_runtime::provider_kind_label(&profile.provider_kind)
                        == measured.provider
                })
                .collect();
            let preferred = measured.profile_id.as_deref().or_else(|| {
                config
                    .chat_model_choice
                    .as_ref()
                    .map(|choice| choice.profile_id.as_str())
            });
            let candidates: Vec<_> = match preferred {
                Some(id) => matching
                    .into_iter()
                    .filter(|profile| profile.id == id)
                    .collect(),
                None if matching.len() == 1 => matching,
                None => Vec::new(),
            };
            for profile in candidates {
                match resolve_selected_provider_with_deps(
                    config.as_ref(),
                    credentials.as_ref(),
                    runtime.credentials_path(),
                    ProviderResolveDeps {
                        catalogs: Some(runtime.catalogs()),
                        cli_providers: Some(runtime.cli_providers()),
                        token_sources: Some(runtime.token_sources()),
                    },
                    &profile.id,
                    Some(&measured.model),
                )
                .await
                {
                        Ok(choice) => {
                            resolved = Some(choice);
                            break;
                        }
                        Err(error) => tracing::debug!(
                            profile_id = %profile.id,
                            %error,
                            "idle compaction provider unavailable"
                        ),
                    }
                }
                let Some(resolved) = resolved else {
                    continue;
                };
                let provider = rushdino_providers::ProviderService::from_config(&resolved.provider_config)?;
                match engine
                    .compact_idle_conversation(&id, &provider, &measured.model, &settings)
                    .await
                {
                    Ok(true) => tracing::info!(conversation_id = %id, "idle session compacted"),
                    Ok(false) | Err(rushdino_common::AppError::Conflict(_)) => {}
                    Err(error) => {
                        tracing::warn!(conversation_id = %id, %error, "idle compaction failed")
                    }
                }
            }
            let _ = engine;
            Ok(())
        }
        .await;
    if let Err(error) = result {
        tracing::warn!(%error, "idle compaction scan failed");
    }
}
