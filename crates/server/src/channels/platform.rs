//! Platform abstraction decoupling the channel gateway from concrete adapters like Telegram.

use std::{
    collections::{HashMap, HashSet},
    fmt,
    sync::Arc,
    time::Duration,
};

use async_trait::async_trait;
use sqlx::SqlitePool;

use rushdino_common::Result;

/// Outgoing delivery failure classified by whether retry is safe without duplicating sends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DeliveryError {
    Permanent(String),
    Transient {
        message: String,
        retry_after: Option<Duration>,
    },
}

impl DeliveryError {
    pub(crate) fn message(&self) -> &str {
        match self {
            Self::Permanent(message) | Self::Transient { message, .. } => message,
        }
    }
}

impl fmt::Display for DeliveryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

#[async_trait]
pub(crate) trait ChannelPlatform: Send + Sync {
    fn id(&self) -> &'static str;
    fn max_message_len(&self) -> usize;
    fn format_hint(&self) -> String;

    async fn cleanup_deleted_bot(
        &self,
        _pool: &SqlitePool,
        _config: &crate::config_store::ConfigStore,
        _bot_id: &str,
    ) -> Result<()> {
        Ok(())
    }

    async fn deliver(
        &self,
        bot_id: &str,
        chat_id: &str,
        thread_id: &str,
        reply_to: Option<&str>,
        text: &str,
    ) -> std::result::Result<Option<String>, DeliveryError>;

    #[allow(clippy::too_many_arguments)]
    async fn send_interactive(
        &self,
        _bot_id: &str,
        _expected_account: u64,
        _chat_id: &str,
        _thread_id: &str,
        _reply_to: Option<&str>,
        _text: &str,
    ) -> std::result::Result<String, DeliveryError> {
        Err(DeliveryError::Permanent(
            "interactive delivery is not supported by this platform".into(),
        ))
    }

    async fn edit_text(
        &self,
        _bot_id: &str,
        _expected_account: u64,
        _chat_id: &str,
        _message_id: &str,
        _text: &str,
    ) -> std::result::Result<(), DeliveryError> {
        Err(DeliveryError::Permanent(
            "message edits are not supported by this platform".into(),
        ))
    }

    async fn set_pin(
        &self,
        _bot_id: &str,
        _expected_account: u64,
        _chat_id: &str,
        _message_id: &str,
        _pin: bool,
    ) -> std::result::Result<(), DeliveryError> {
        Err(DeliveryError::Permanent(
            "message pinning is not supported by this platform".into(),
        ))
    }

    #[allow(clippy::too_many_arguments)]
    async fn send_poll(
        &self,
        _bot_id: &str,
        _expected_account: u64,
        _chat_id: &str,
        _thread_id: &str,
        _question: &str,
        _options: &[String],
    ) -> std::result::Result<String, DeliveryError> {
        Err(DeliveryError::Permanent(
            "polls are not supported by this platform".into(),
        ))
    }

    async fn deliver_media(
        &self,
        _bot_id: &str,
        _chat_id: &str,
        _thread_id: &str,
        _reply_to: Option<&str>,
        _media: crate::telegram::TelegramMedia,
        _caption: &str,
    ) -> std::result::Result<Option<String>, DeliveryError> {
        Err(DeliveryError::Permanent(
            "media delivery is not supported by this platform".to_owned(),
        ))
    }

    #[allow(clippy::too_many_arguments)]
    async fn deliver_card(
        &self,
        _bot_id: &str,
        _expected_account: u64,
        _chat_id: &str,
        _thread_id: &str,
        _reply_to: Option<&str>,
        _text: &str,
        _media: Option<crate::telegram::TelegramMedia>,
        _markup: &serde_json::Value,
    ) -> std::result::Result<Option<String>, DeliveryError> {
        Err(DeliveryError::Permanent(
            "card delivery is not supported by this platform".to_owned(),
        ))
    }

    async fn update_profile(&self, _bot_id: &str, _change: super::ProfileChange) -> Result<()> {
        Err(rushdino_common::AppError::Agent(
            "This platform does not support profile changes".into(),
        ))
    }

    fn telegram_account_id(&self, _bot_id: &str) -> Option<u64> {
        None
    }

    async fn set_message_reaction(
        &self,
        _bot_id: &str,
        _chat_id: &str,
        _message_id: &str,
        _emoji: &str,
    ) -> std::result::Result<(), DeliveryError> {
        Err(DeliveryError::Permanent(
            "message reactions are not supported by this platform".to_owned(),
        ))
    }

    async fn resolve_bot_usernames(
        &self,
        pool: &SqlitePool,
        bot_ids: &[String],
    ) -> Result<HashMap<String, String>>;

    async fn is_operator(&self, pool: &SqlitePool, platform_user_id: &str) -> Result<bool>;

    async fn operator_user_ids(&self, pool: &SqlitePool) -> Result<HashSet<String>>;
}

#[derive(Default)]
pub(crate) struct ChannelPlatformRegistry {
    platforms: HashMap<&'static str, Arc<dyn ChannelPlatform>>,
}

impl ChannelPlatformRegistry {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn register(&mut self, platform: Arc<dyn ChannelPlatform>) {
        self.platforms.insert(platform.id(), platform);
    }

    pub(crate) fn get(&self, id: &str) -> Option<&Arc<dyn ChannelPlatform>> {
        self.platforms.get(id)
    }
}
