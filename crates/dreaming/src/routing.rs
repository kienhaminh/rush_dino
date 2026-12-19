//! A dream takes one snapshot of the models available on its bots' connections.
use std::collections::BTreeMap;

use rushdino_common::{AppError, Result};
use sqlx::SqlitePool;

use super::judge::{DecisionsClient, DreamJudge};
use rushdino_agent::{
    agent_manager::{AgentManager, AgentTemplate},
    background_model::{BackgroundChoice, BackgroundModels},
    jev::JevClient,
};

pub(super) struct DreamChoices(BTreeMap<String, Result<BackgroundChoice>>, String);

impl DreamChoices {
    pub(super) async fn resolve(models: &BackgroundModels, bots: &AgentManager) -> Self {
        let mut snapshot = ConnectionChoices {
            models,
            cache: BTreeMap::new(),
        };
        let mut choices = BTreeMap::new();
        // Guidance targets use the symbolic scope "main"; routes use bot IDs.
        choices.insert("main".to_owned(), snapshot.for_bot(&bots.get_main()).await);
        for bot in std::iter::once(bots.get_main()).chain(bots.list()) {
            let choice = snapshot.for_bot(&bot).await;
            choices.insert(bot.id, choice);
        }
        Self(choices, bots.get_main().id)
    }
}

type ConnectionRequest = (Option<String>, Option<String>);
struct ConnectionChoices<'a> {
    models: &'a BackgroundModels,
    cache: BTreeMap<ConnectionRequest, std::result::Result<BackgroundChoice, String>>,
}

impl ConnectionChoices<'_> {
    async fn choice(
        &mut self,
        profile: Option<&str>,
        model: Option<&str>,
    ) -> Result<BackgroundChoice> {
        let key = (profile.map(str::to_owned), model.map(str::to_owned));
        if let Some(cached) = self.cache.get(&key) {
            return cached.clone().map_err(AppError::Provider);
        }
        let choice = self.models.dream_choice(profile, model).await;
        self.cache
            .insert(key, choice.as_ref().cloned().map_err(ToString::to_string));
        choice
    }

    async fn for_bot(&mut self, bot: &AgentTemplate) -> Result<BackgroundChoice> {
        let profile = bot
            .profile_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let model = bot
            .model
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if profile.is_some() && model.is_some() {
            return self.choice(profile, model).await;
        }
        let default = self.choice(profile, None).await?;
        if model.is_none() && bot.model_tier.is_none() {
            return Ok(default);
        }
        let preferred =
            rushdino_agent::model_choice::resolve_agent_model(bot, &default.provider).model;
        if preferred == default.model {
            return Ok(default);
        }
        self.choice(default.profile_id.as_deref(), Some(&preferred))
            .await
    }
}

pub(crate) struct DreamRoute<'a> {
    pub choice: &'a BackgroundChoice,
    pub judge: DreamJudge<'a>,
}

pub(crate) struct DreamRoutes<'a>(BTreeMap<String, Result<DreamRoute<'a>>>, String);

impl<'a> DreamRoutes<'a> {
    pub(super) fn new(
        choices: &'a DreamChoices,
        jev: Option<&'a JevClient>,
        decisions: Option<&'a DecisionsClient>,
        pool: &'a SqlitePool,
        dream: &'a str,
        budget: u64,
    ) -> Self {
        Self(
            choices
                .0
                .iter()
                .map(|(bot, result)| {
                    let route = result
                        .as_ref()
                        .map(|choice| DreamRoute {
                            choice,
                            judge: DreamJudge::new(jev, decisions, &choice.provider, &choice.model)
                                .with_budget(pool, dream, budget),
                        })
                        .map_err(|error| AppError::Provider(error.to_string()));
                    (bot.clone(), route)
                })
                .collect(),
            choices.1.clone(),
        )
    }

    pub(crate) fn main_id(&self) -> &str {
        &self.1
    }

    pub(crate) fn has_bot(&self, bot: &str) -> bool {
        self.0.contains_key(bot)
            || (bot == rushdino_agent::agent_manager::MAIN_BOT_SLUG
                && self.0.contains_key(self.main_id()))
    }

    pub(crate) fn get(&self, bot: &str) -> Result<&DreamRoute<'a>> {
        self.0
            .get(bot)
            .or_else(|| {
                (bot == "main")
                    .then(|| self.0.get(self.main_id()))
                    .flatten()
            })
            .ok_or_else(|| AppError::Provider(format!("no dream model for bot {bot}")))?
            .as_ref()
            .map_err(|error| {
                AppError::Provider(format!("dream model unavailable for {bot}: {error}"))
            })
    }

    #[cfg(test)]
    pub(crate) fn single_for_test(
        bot: &str,
        choice: &'a BackgroundChoice,
        judge: DreamJudge<'a>,
    ) -> Self {
        let mut routes = Self::for_test([(bot, choice, judge)]);
        routes.1 = bot.to_owned();
        routes
    }

    #[cfg(test)]
    pub(crate) fn for_test<'b>(
        routes: impl IntoIterator<Item = (&'b str, &'a BackgroundChoice, DreamJudge<'a>)>,
    ) -> Self {
        Self(
            routes
                .into_iter()
                .map(|(bot, choice, judge)| (bot.to_owned(), Ok(DreamRoute { choice, judge })))
                .collect(),
            "main".to_owned(),
        )
    }
}

/// Legacy questions record the bot that asked Main, not the bot receiving the answer.
pub(super) fn is_legacy_main_question(
    observation: &rushdino_agent::observations::Observation,
) -> bool {
    observation
        .source_id
        .strip_prefix("question:")
        .is_some_and(|id| !id.is_empty())
        && observation.provenance == rushdino_agent::observations::Provenance::User
        && observation.kind == rushdino_agent::observations::ObservationKind::QuestionAnswer
        && observation.signal.as_deref() == Some("asked_user")
        && observation.evidence.conversation_id.is_none()
}

/// Resolve ownership before sharing an observation with any dream model.
/// Ambiguous or outside-channel evidence is never assigned to a fallback model.
pub(super) async fn observation_owner(
    pool: &SqlitePool,
    observation: &rushdino_agent::observations::Observation,
) -> Result<Option<String>> {
    let main_id = rushdino_common::bot_identity::main_id(pool).await?;
    if is_legacy_main_question(observation) {
        return Ok(Some(main_id));
    }
    let explicit = observation
        .evidence
        .agent_id
        .as_deref()
        .filter(|id| !id.trim().is_empty());
    let conversation = observation.evidence.conversation_id.as_deref();
    let attributed = if let Some(id) = conversation {
        if id.contains("@channel-")
            || id.contains("@trigger-")
            || id.starts_with("channel-")
            || id.starts_with("trigger-")
        {
            return Ok(None);
        }
        let row: Option<(String, String)> =
            sqlx::query_as("SELECT kind,source FROM conversations WHERE id=?1")
                .bind(id)
                .fetch_optional(pool)
                .await?;
        let Some((kind, source)) = row else {
            return Ok(None);
        };
        if let Some(bot) = super::idle_gate::inbox_bot_id(id) {
            (kind == "agent" && source == "agent").then(|| bot.to_owned())
        } else if let Some(bot) = id.strip_prefix("desktop-peer:") {
            (kind == "user" && source == "desktop_peer" && !bot.is_empty()).then(|| bot.to_owned())
        } else if let Some(bot) = id
            .strip_prefix("telegram-dm:")
            .and_then(|s| s.split(':').next())
        {
            (kind == "user"
                && source == "telegram_dm"
                && rushdino_agent::operator_chat::is_dm(bot, id))
            .then(|| bot.to_owned())
        } else if kind == "user" && matches!(source.as_str(), "desktop" | "session") {
            Some(main_id.clone())
        } else {
            None
        }
    } else {
        None
    };
    if explicit.is_some_and(|id| attributed.as_deref().is_some_and(|found| found != id)) {
        return Ok(None);
    }
    if conversation.is_some() && attributed.is_none() {
        return Ok(None);
    }
    // Legacy install-scoped observations have no bot or conversation attribution.
    Ok(explicit
        .or(attributed.as_deref())
        .or_else(|| conversation.is_none().then_some(main_id.as_str()))
        .map(str::to_owned))
}
