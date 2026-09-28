use std::time::Duration;

use serde::{de::DeserializeOwned, Deserialize, Serialize};

#[derive(Clone)]
pub(super) struct TelegramClient {
    client: reqwest::Client,
    base_url: String,
    token: String,
}

#[derive(Debug, Clone)]
pub(super) struct BotIdentity {
    pub id: i64,
    pub username: Option<String>,
}

#[derive(Debug, Clone)]
pub(super) struct ApiFailure {
    pub category: &'static str,
    pub retry_after_secs: Option<u64>,
}

#[derive(Debug, Deserialize)]
pub(super) struct TelegramUpdate {
    pub update_id: i64,
    pub message: Option<TelegramMessage>,
}

#[derive(Debug, Deserialize)]
pub(super) struct TelegramMessage {
    pub message_id: i64,
    pub date: Option<i64>,
    pub from: Option<TelegramUser>,
    pub sender_chat: Option<TelegramChat>,
    pub chat: TelegramChat,
    pub text: Option<String>,
    pub message_thread_id: Option<i64>,
    #[serde(default)]
    pub entities: Vec<TelegramMessageEntity>,
    pub reply_to_message: Option<Box<TelegramMessage>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct TelegramUser {
    pub id: i64,
    #[serde(default)]
    pub is_bot: bool,
    pub first_name: Option<String>,
    pub last_name: Option<String>,
    pub username: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct TelegramChat {
    pub id: i64,
    #[serde(rename = "type")]
    pub kind: String,
    pub title: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct TelegramMessageEntity {
    #[serde(rename = "type")]
    pub kind: String,
    pub offset: u32,
    pub length: u32,
    pub user: Option<TelegramUser>,
}

#[derive(Serialize)]
struct ReplyParameters {
    message_id: i64,
    allow_sending_without_reply: bool,
}

#[derive(Debug, Deserialize)]
struct ApiEnvelope<T> {
    ok: bool,
    result: Option<T>,
    error_code: Option<u16>,
    parameters: Option<ApiParameters>,
}

#[derive(Debug, Deserialize)]
struct ApiParameters {
    retry_after: Option<u64>,
}

#[derive(Serialize)]
struct GetUpdatesRequest<'a> {
    offset: i64,
    timeout: u8,
    allowed_updates: [&'a str; 1],
}

#[derive(Serialize)]
struct SendMessageRequest<'a> {
    chat_id: i64,
    text: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    message_thread_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reply_parameters: Option<ReplyParameters>,
}

impl TelegramClient {
    pub fn new(base_url: &str, token: &str) -> std::result::Result<Self, ApiFailure> {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| ApiFailure {
                category: "telegram_client_unavailable",
                retry_after_secs: None,
            })?;
        Ok(Self {
            client,
            base_url: base_url.trim_end_matches('/').to_owned(),
            token: token.to_owned(),
        })
    }

    fn method_url(&self, method: &str) -> String {
        format!("{}/bot{}/{method}", self.base_url, self.token)
    }

    async fn read_response<T: DeserializeOwned>(
        &self,
        response: reqwest::Response,
    ) -> std::result::Result<T, ApiFailure> {
        let status = response.status();
        let envelope = response
            .json::<ApiEnvelope<T>>()
            .await
            .map_err(|_| ApiFailure {
                category: if status == reqwest::StatusCode::CONFLICT {
                    "polling_conflict"
                } else {
                    "invalid_telegram_response"
                },
                retry_after_secs: None,
            })?;
        if !status.is_success() || !envelope.ok {
            return Err(api_failure(
                status,
                envelope.error_code,
                envelope.parameters,
            ));
        }
        envelope.result.ok_or(ApiFailure {
            category: "invalid_telegram_response",
            retry_after_secs: None,
        })
    }

    pub async fn get_me(&self) -> std::result::Result<BotIdentity, ApiFailure> {
        let response = self
            .client
            .get(self.method_url("getMe"))
            .timeout(Duration::from_secs(20))
            .send()
            .await
            .map_err(|_| ApiFailure {
                category: "telegram_unreachable",
                retry_after_secs: None,
            })?;
        let result: TelegramUserResult = self.read_response(response).await?;
        if !result.is_bot || result.id <= 0 || result.id > 4_503_599_627_370_495 {
            return Err(ApiFailure {
                category: "invalid_telegram_bot_identity",
                retry_after_secs: None,
            });
        }
        Ok(BotIdentity {
            id: result.id,
            username: result.username,
        })
    }

    pub async fn get_updates(
        &self,
        offset: i64,
    ) -> std::result::Result<Vec<TelegramUpdate>, ApiFailure> {
        let request = GetUpdatesRequest {
            offset,
            timeout: 10,
            allowed_updates: ["message"],
        };
        let response = self
            .client
            .post(self.method_url("getUpdates"))
            .json(&request)
            .timeout(Duration::from_secs(20))
            .send()
            .await
            .map_err(|_| ApiFailure {
                category: "telegram_unreachable",
                retry_after_secs: None,
            })?;
        self.read_response(response).await
    }

    pub async fn send_message(
        &self,
        chat_id: i64,
        text: &str,
        message_thread_id: Option<i64>,
        reply_to_message_id: Option<i64>,
    ) -> std::result::Result<(), ApiFailure> {
        let reply_parameters = reply_to_message_id.map(|message_id| ReplyParameters {
            message_id,
            allow_sending_without_reply: true,
        });
        let response = self
            .client
            .post(self.method_url("sendMessage"))
            .json(&SendMessageRequest {
                chat_id,
                text,
                message_thread_id,
                reply_parameters,
            })
            .timeout(Duration::from_secs(20))
            .send()
            .await
            .map_err(|_| ApiFailure {
                category: "telegram_unreachable",
                retry_after_secs: None,
            })?;
        self.read_response::<serde_json::Value>(response)
            .await
            .map(|_| ())
    }
}

#[derive(Debug, Deserialize)]
struct TelegramUserResult {
    id: i64,
    is_bot: bool,
    username: Option<String>,
}

fn api_failure(
    status: reqwest::StatusCode,
    error_code: Option<u16>,
    parameters: Option<ApiParameters>,
) -> ApiFailure {
    let status = error_code.unwrap_or(status.as_u16());
    let category = match status {
        401 => "telegram_authentication_failed",
        409 => "polling_conflict",
        429 => "telegram_rate_limited",
        500..=599 => "telegram_unavailable",
        _ => "telegram_api_rejected_request",
    };
    ApiFailure {
        category,
        retry_after_secs: parameters.and_then(|value| value.retry_after),
    }
}
