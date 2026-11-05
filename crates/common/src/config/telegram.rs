use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct TelegramConfig {
    pub enabled: bool,
    pub delivery_transport: TelegramDeliveryTransport,
    pub allowed_user_ids: Vec<i64>,
    pub api_base_url: String,
    pub allowed_group_ids: Vec<i64>,
    pub group_response_mode: TelegramGroupResponseMode,
    pub group_cooldown_secs: u64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum TelegramDeliveryTransport {
    #[default]
    BotApi,
    Mtproto,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum TelegramGroupResponseMode {
    #[default]
    Selective,
    MentionsOnly,
}

impl Default for TelegramConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            delivery_transport: TelegramDeliveryTransport::default(),
            allowed_user_ids: Vec::new(),
            api_base_url: "https://api.telegram.org".to_owned(),
            allowed_group_ids: Vec::new(),
            group_response_mode: TelegramGroupResponseMode::Selective,
            group_cooldown_secs: 60,
        }
    }
}

impl TelegramConfig {
    pub fn validate(&self) -> crate::Result<()> {
        if self
            .allowed_user_ids
            .iter()
            .any(|id| *id <= 0 || *id > 4_503_599_627_370_495)
        {
            return Err(crate::AppError::Validation(
                "telegram.allowed_user_ids must contain positive Telegram user IDs no larger than 2^52-1".to_owned(),
            ));
        }
        if self
            .allowed_group_ids
            .iter()
            .any(|id| *id >= 0 || *id < -4_503_599_627_370_495)
        {
            return Err(crate::AppError::Validation(
                "telegram.allowed_group_ids must contain negative Telegram group IDs no smaller than -(2^52-1)".to_owned(),
            ));
        }
        if !(10..=3_600).contains(&self.group_cooldown_secs) {
            return Err(crate::AppError::Validation(
                "telegram.group_cooldown_secs must be between 10 and 3600 seconds".to_owned(),
            ));
        }

        let parsed = reqwest::Url::parse(self.api_base_url.trim()).map_err(|_| {
            crate::AppError::Validation("telegram.api_base_url is invalid".to_owned())
        })?;
        let local_http = parsed.scheme() == "http"
            && (parsed.host_str() == Some("localhost")
                || parsed
                    .host_str()
                    .and_then(|host| host.parse::<std::net::IpAddr>().ok())
                    .is_some_and(|ip| ip.is_loopback()));
        let official_https = parsed.scheme() == "https"
            && parsed.host_str() == Some("api.telegram.org")
            && parsed.port_or_known_default() == Some(443);
        if (!local_http && !official_https)
            || !parsed.username().is_empty()
            || parsed.password().is_some()
            || parsed.query().is_some()
            || parsed.fragment().is_some()
            || !matches!(parsed.path(), "" | "/")
        {
            return Err(crate::AppError::Validation(
                "telegram.api_base_url must be https://api.telegram.org or an HTTP loopback URL"
                    .to_owned(),
            ));
        }
        Ok(())
    }
}

pub fn validate_telegram_bot_token(token: &str) -> crate::Result<()> {
    let Some((bot_id, secret)) = token.trim().split_once(':') else {
        return Err(crate::AppError::Validation(
            "credentials.telegram_bot_token is not a valid Telegram bot token".to_owned(),
        ));
    };
    let parsed_bot_id = bot_id.parse::<u64>().ok();
    if parsed_bot_id.is_none_or(|id| id == 0 || id > 4_503_599_627_370_495)
        || secret.len() < 20
        || secret.len() > 128
        || !secret
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
    {
        return Err(crate::AppError::Validation(
            "credentials.telegram_bot_token is not a valid Telegram bot token".to_owned(),
        ));
    }
    Ok(())
}
