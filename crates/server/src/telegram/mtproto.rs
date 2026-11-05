use std::{path::Path, sync::Arc, time::Duration};

use axum::{extract::State, Json};
use grammers_client::{
    sender::{ConnectionParams, InvocationError, NoRetries, SenderPool},
    tl, Client,
};
use grammers_session::{types::PeerId, Session};
use rushdino_common::{AppConfig, CredentialsConfig, Result};
use serde::Serialize;
use sha2::{Digest, Sha256};
use tokio::task::JoinHandle;

use super::mtproto_session::DurableSession;
use crate::state::AppState;

const RPC_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug)]
pub(super) struct Failure {
    pub message: &'static str,
    pub retry_after_secs: Option<u64>,
}

impl Failure {
    fn connection() -> Self {
        Self {
            message: "MTProto connection failed. Check API credentials and connectivity.",
            retry_after_secs: None,
        }
    }
    fn rpc(error: InvocationError) -> Self {
        match error {
            InvocationError::Rpc(error) if error.code == 420 => Self {
                message: "Telegram requested a delay before retrying MTProto delivery.",
                retry_after_secs: error.value.map(u64::from),
            },
            InvocationError::Rpc(error) if error.code == 401 => Self {
                message: "MTProto authorization expired or was revoked. Check Telegram credentials.", retry_after_secs: Some(60),
            },
            InvocationError::Rpc(error) if error.name == "RANDOM_ID_DUPLICATE" => Self {
                message: "Telegram is still reconciling this message; retrying with the same delivery ID.", retry_after_secs: Some(5),
            },
            _ => Self { message: "MTProto delivery was not confirmed; retrying with the same delivery ID.", retry_after_secs: None },
        }
    }
}

pub(super) fn credential_fingerprint(credentials: &CredentialsConfig) -> String {
    let mut digest = Sha256::new();
    for value in [
        credentials.telegram_api_id.unwrap_or_default().to_string(),
        credentials.telegram_api_hash.clone().unwrap_or_default(),
        credentials.telegram_bot_token.clone().unwrap_or_default(),
    ] {
        digest.update((value.len() as u64).to_be_bytes());
        digest.update(value.as_bytes());
    }
    hex::encode(digest.finalize())
}

pub(super) struct Connection {
    pub fingerprint: String,
    pub bot_id: i64,
    client: Client,
    runner: JoinHandle<()>,
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.runner.abort();
    }
}

impl Connection {
    pub(super) async fn connect(
        config_path: &Path,
        credentials_path: &Path,
        credentials: &CredentialsConfig,
    ) -> std::result::Result<Self, Failure> {
        let api_id = credentials
            .telegram_api_id
            .filter(|id| *id > 0)
            .ok_or_else(Failure::connection)?;
        let hash = credentials
            .telegram_api_hash
            .as_deref()
            .filter(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or_else(Failure::connection)?;
        let token = credentials
            .telegram_bot_token
            .as_deref()
            .ok_or_else(Failure::connection)?;
        let session = Arc::new(
            DurableSession::load(config_path, credentials_path, credentials)
                .map_err(|_| Failure::connection())?,
        );
        let SenderPool {
            runner,
            handle,
            updates,
        } = SenderPool::with_configuration(
            session.clone(),
            api_id,
            ConnectionParams {
                retry_policy: Box::new(NoRetries),
                ..Default::default()
            },
        );
        let client = Client::new(handle.clone());
        // Outbound-only: never subscribe a second session to the bot's incoming updates.
        drop(updates);
        let mut connection = Self {
            fingerprint: credential_fingerprint(credentials),
            bot_id: 0,
            client,
            runner: tokio::spawn(runner.run()),
        };
        let authorize = async {
            let self_request = tl::functions::InvokeWithoutUpdates {
                query: tl::functions::users::GetUsers {
                    id: vec![tl::enums::InputUser::UserSelf],
                },
            };
            let identity = match connection.client.invoke(&self_request).await {
                Ok(users) => users.into_iter().next(),
                Err(InvocationError::Rpc(error)) if error.code == 401 => {
                    let login = tl::functions::InvokeWithoutUpdates {
                        query: tl::functions::auth::ImportBotAuthorization {
                            flags: 0,
                            api_id,
                            api_hash: hash.into(),
                            bot_auth_token: token.into(),
                        },
                    };
                    let mut result = connection.client.invoke(&login).await;
                    if let Err(InvocationError::Rpc(error)) = &result {
                        if error.code == 303 {
                            let dc = error
                                .value
                                .and_then(|id| i32::try_from(id).ok())
                                .filter(|id| (1..=5).contains(id))
                                .ok_or_else(Failure::connection)?;
                            if let Ok(old_dc) = session.home_dc_id() {
                                handle.disconnect_from_dc(old_dc);
                            }
                            session
                                .set_home_dc_id(dc)
                                .await
                                .map_err(|_| Failure::connection())?;
                            result = connection.client.invoke(&login).await;
                        }
                    }
                    match result.map_err(Failure::rpc)? {
                        tl::enums::auth::Authorization::Authorization(auth) => Some(auth.user),
                        _ => None,
                    }
                }
                Err(error) => return Err(Failure::rpc(error)),
            };
            match identity {
                Some(tl::enums::User::User(user)) if user.bot && user.id > 0 => Ok(user.id),
                _ => Err(Failure::connection()),
            }
        };
        connection.bot_id = tokio::time::timeout(RPC_TIMEOUT, authorize)
            .await
            .map_err(|_| Failure::connection())??;
        if token
            .split_once(':')
            .and_then(|(id, _)| id.parse::<i64>().ok())
            != Some(connection.bot_id)
        {
            return Err(Failure::connection());
        }
        Ok(connection)
    }

    pub(super) async fn send(
        &self,
        chat_id: i64,
        text: &str,
        topic: Option<i64>,
        reply: Option<i64>,
        random_id: i64,
    ) -> std::result::Result<(), Failure> {
        let request = send_request(chat_id, text, topic, reply, random_id)?;
        let result = tokio::time::timeout(
            RPC_TIMEOUT,
            self.client
                .invoke(&tl::functions::InvokeWithoutUpdates { query: request }),
        )
        .await
        .map_err(|_| Failure::rpc_timeout())?
        .map_err(Failure::rpc)?;
        if acknowledges(&result, random_id) {
            Ok(())
        } else {
            Err(Failure::rpc_timeout())
        }
    }
}

impl Failure {
    fn rpc_timeout() -> Self {
        Self {
            message: "MTProto acknowledgement is pending; retrying with the same delivery ID.",
            retry_after_secs: None,
        }
    }
}

fn send_request(
    chat_id: i64,
    text: &str,
    topic: Option<i64>,
    reply: Option<i64>,
    random_id: i64,
) -> std::result::Result<tl::functions::messages::SendMessage, Failure> {
    let peer = PeerId::from_bot_api_dialog_id(chat_id).ok_or_else(Failure::connection)?;
    if random_id == 0 {
        return Err(Failure::connection());
    }
    let convert = |id| {
        i32::try_from(id)
            .ok()
            .filter(|id| *id > 0)
            .ok_or_else(Failure::connection)
    };
    let topic = topic.map(convert).transpose()?;
    let reply = reply.map(convert).transpose()?;
    let reply_to = reply.or(topic).map(|id| {
        tl::types::InputReplyToMessage {
            reply_to_msg_id: id,
            top_msg_id: topic.filter(|topic| *topic != 1 && *topic != id),
            reply_to_peer_id: None,
            quote_text: None,
            quote_entities: None,
            quote_offset: None,
            monoforum_peer_id: None,
            todo_item_id: None,
            poll_option: None,
        }
        .into()
    });
    Ok(tl::functions::messages::SendMessage {
        no_webpage: true,
        silent: false,
        background: false,
        clear_draft: false,
        peer: peer.to_ambient_ref().into(),
        reply_to,
        message: text.into(),
        random_id,
        reply_markup: None,
        entities: None,
        schedule_date: None,
        schedule_repeat_period: None,
        send_as: None,
        noforwards: false,
        update_stickersets_order: false,
        invert_media: false,
        quick_reply_shortcut: None,
        effect: None,
        allow_paid_floodskip: false,
        allow_paid_stars: None,
        suggested_post: None,
        rich_message: None,
    })
}

fn acknowledges(result: &tl::enums::Updates, random_id: i64) -> bool {
    let matches_id = |update: &tl::enums::Update| matches!(update, tl::enums::Update::MessageId(id) if id.random_id == random_id && id.id > 0);
    match result {
        tl::enums::Updates::UpdateShortSentMessage(message) => message.out && message.id > 0,
        tl::enums::Updates::Updates(updates) => updates.updates.iter().any(matches_id),
        tl::enums::Updates::Combined(updates) => updates.updates.iter().any(matches_id),
        tl::enums::Updates::UpdateShort(update) => matches_id(&update.update),
        _ => false,
    }
}

#[derive(Serialize)]
pub(crate) struct TestResponse {
    connected: bool,
    error: Option<&'static str>,
}

pub(crate) async fn test_connection(State(state): State<AppState>) -> Result<Json<TestResponse>> {
    let config = AppConfig::load_from_path(&state.config_path)?;
    let credentials =
        CredentialsConfig::load_from_path(&state.credentials_path)?.with_env_fallbacks();
    let result = if !config.telegram.enabled {
        Err(Failure {
            message: "Enable Telegram and save the settings before testing MTProto.",
            retry_after_secs: None,
        })
    } else {
        Connection::connect(&state.config_path, &state.credentials_path, &credentials)
            .await
            .map(|_| ())
    };
    Ok(Json(TestResponse {
        connected: result.is_ok(),
        error: result.err().map(|error| error.message),
    }))
}

#[cfg(test)]
#[path = "mtproto_tests.rs"]
mod tests;
