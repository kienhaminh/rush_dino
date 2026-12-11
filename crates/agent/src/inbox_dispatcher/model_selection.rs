use std::sync::Arc;

use rushdino_common::{AppError, Result};

use super::InboxDispatcher;
use crate::{
    agent_manager::AgentTemplate, agent_message_store::AgentMessage, engine::AgentConfig,
    tracing::ModelIdentity,
};

impl InboxDispatcher {
    /// The provider and config for an unattended turn of `template`.
    pub(crate) async fn background_turn(
        &self,
        template: &AgentTemplate,
        config: &AgentConfig,
    ) -> (Arc<rushdino_providers::Provider>, AgentConfig) {
        let thinking_level = template
            .effort
            .clone()
            .unwrap_or_else(|| config.thinking_level.clone());
        let Some(background) = &self.background else {
            let config = AgentConfig {
                model_override: crate::model_choice::model_override(template, &self.turn.provider)
                    .or_else(|| config.model_override.clone()),
                thinking_level,
                ..config.clone()
            };
            return (self.turn.provider.clone(), config);
        };
        let choice = background.choose(template).await;
        let config = AgentConfig {
            model_override: Some(choice.model),
            thinking_level,
            ..config.clone()
        };
        (choice.provider, config)
    }

    pub(super) async fn resolve_teammate_model(
        &self,
        template: &AgentTemplate,
        message: &AgentMessage,
    ) -> Result<(
        Arc<rushdino_providers::Provider>,
        AgentConfig,
        Option<ModelIdentity>,
    )> {
        let bot_thinking = template
            .effort
            .clone()
            .unwrap_or_else(|| self.turn.config.thinking_level.clone());
        if let Some(raw) = message.assignment_tier.as_deref() {
            let tier = rushdino_providers::ModelTier::parse(raw)
                .ok_or_else(|| AppError::Validation("invalid persisted assignment tier".into()))?;
            let profile_id = message.assignment_profile_id.as_deref().ok_or_else(|| {
                AppError::Validation("assignment is missing its provider profile".into())
            })?;
            let background = self.background.as_ref().ok_or_else(|| {
                AppError::Provider("assignment provider profile resolution unavailable".into())
            })?;
            let model = message.assignment_model.as_deref().ok_or_else(|| {
                AppError::Validation("assignment is missing its originating model".into())
            })?;
            let profile = background.assignment_pinned(profile_id, model).await?;
            let selected = crate::model_choice::resolve_delegation_model(&profile.provider, tier);
            let choice = background
                .assignment_pinned(profile_id, &selected.model)
                .await?;
            let identity = Some(choice.trace_identity());
            let provider = choice.provider;
            let config = AgentConfig {
                model_override: Some(selected.model),
                thinking_level: bot_thinking,
                ..self.turn.config.clone()
            };
            Ok((provider, config, identity))
        } else if let (Some(pid), Some(pinned_model), Some(background)) = (
            template
                .profile_id
                .as_deref()
                .filter(|s| !s.trim().is_empty()),
            template.model.as_deref().filter(|s| !s.trim().is_empty()),
            self.background.as_ref(),
        ) {
            let choice = background.assignment_pinned(pid, pinned_model).await?;
            let identity = Some(choice.trace_identity());
            let provider = choice.provider;
            let config = AgentConfig {
                model_override: Some(choice.model),
                thinking_level: bot_thinking,
                ..self.turn.config.clone()
            };
            Ok((provider, config, identity))
        } else if let (Some(profile_id), Some(model)) = (
            message.assignment_profile_id.as_deref(),
            message.assignment_model.as_deref(),
        ) {
            if let Some(background) = self.background.as_ref() {
                let choice = background.assignment_pinned(profile_id, model).await?;
                let identity = Some(choice.trace_identity());
                let provider = choice.provider;
                let config = AgentConfig {
                    model_override: Some(choice.model),
                    thinking_level: bot_thinking,
                    ..self.turn.config.clone()
                };
                Ok((provider, config, identity))
            } else {
                let (provider, config) = self.background_turn(template, &self.turn.config).await;
                Ok((provider, config, None))
            }
        } else if let (Some(pinned_model), Some(background)) = (
            template.model.as_deref().filter(|s| !s.trim().is_empty()),
            self.background.as_ref(),
        ) {
            if let Ok(selected) = background.selected_profile().await {
                let preview = background
                    .assignment_pinned(&selected.profile_id, pinned_model)
                    .await?;
                let effective_model =
                    crate::model_choice::resolve_agent_model(template, &preview.provider).model;
                let choice = background
                    .assignment_pinned(&selected.profile_id, &effective_model)
                    .await?;
                let identity = Some(choice.trace_identity());
                let provider = choice.provider;
                let config = AgentConfig {
                    model_override: Some(choice.model),
                    thinking_level: bot_thinking,
                    ..self.turn.config.clone()
                };
                Ok((provider, config, identity))
            } else {
                let (provider, config) = self.background_turn(template, &self.turn.config).await;
                Ok((provider, config, None))
            }
        } else {
            let (provider, config) = self.background_turn(template, &self.turn.config).await;
            Ok((provider, config, None))
        }
    }
}
