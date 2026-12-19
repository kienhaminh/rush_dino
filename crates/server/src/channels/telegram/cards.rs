//! The keyboard sent to Telegram and the private map from a button press to a choice.
use std::collections::BTreeMap;

use rushdino_common::{AppError, Result};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{Row, Sqlite, SqlitePool, Transaction};
use uuid::Uuid;

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct Button {
    /// Visible button label.
    text: String,
    /// Choice returned to this bot when pressed. Supply exactly one of value or url.
    value: Option<String>,
    /// HTTPS link to open in Telegram. Link buttons do not notify the bot.
    url: Option<String>,
}

pub(crate) struct Card {
    pub id: String,
    pub markup: Value,
    prompt: String,
    choices: BTreeMap<String, (String, String)>,
}

pub(crate) struct Selection {
    pub card_id: String,
    pub channel_id: Option<String>,
    pub prompt: String,
    pub label: String,
    pub value: String,
}

fn invalid(reason: &str) -> AppError {
    AppError::Validation(reason.to_owned())
}

impl Card {
    pub fn new(buttons: Vec<Vec<Button>>, prompt: &str) -> Result<Self> {
        if buttons.is_empty() || buttons.iter().map(Vec::len).sum::<usize>() > 100 {
            return Err(invalid("a Telegram card requires 1 to 100 buttons"));
        }
        let id = Uuid::new_v4().simple().to_string();
        let mut choices = BTreeMap::new();
        let mut keyboard = Vec::with_capacity(buttons.len());
        for row in buttons {
            if row.is_empty() || row.len() > 8 {
                return Err(invalid(
                    "each Telegram keyboard row requires 1 to 8 buttons",
                ));
            }
            let mut rendered = Vec::with_capacity(row.len());
            for button in row {
                let text = button.text.trim();
                if text.is_empty()
                    || text.chars().count() > 64
                    || text.chars().any(char::is_control)
                {
                    return Err(invalid(
                        "a button needs a single-line label of 1 to 64 characters",
                    ));
                }
                let wire = match (button.value, button.url) {
                    (Some(value), None) => {
                        if value.trim().is_empty() || value.len() > 1024 {
                            return Err(invalid(
                                "a button choice requires a value of 1 to 1024 bytes",
                            ));
                        }
                        let token = format!("rd:{id}:{}", choices.len());
                        choices.insert(token.clone(), (text.to_owned(), value));
                        json!({"text":text, "callback_data": token})
                    }
                    (None, Some(raw)) => {
                        let url = url::Url::parse(&raw)
                            .map_err(|_| invalid("invalid Telegram button URL"))?;
                        if url.scheme() != "https"
                            || url.host_str().is_none()
                            || !url.username().is_empty()
                            || url.password().is_some()
                            || raw.len() > 2048
                            || raw.chars().any(char::is_control)
                        {
                            return Err(invalid(
                                "a link button needs an HTTPS URL without credentials",
                            ));
                        }
                        json!({"text":text, "url":url.as_str()})
                    }
                    _ => return Err(invalid("a button requires exactly one of value or url")),
                };
                rendered.push(wire);
            }
            keyboard.push(rendered);
        }
        Ok(Self {
            id,
            markup: json!({"inline_keyboard":keyboard}),
            prompt: prompt.to_owned(),
            choices,
        })
    }

    pub async fn store(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        bot: &str,
        account: u64,
        chat: i64,
        thread: &str,
        outbound_id: Option<&str>,
    ) -> Result<()> {
        sqlx::query("INSERT INTO telegram_cards (id,bot_id,account_id,chat_id,thread_id,outbound_id,prompt,markup,choices)
                     VALUES (?,?,?,?,?,?,?,?,?)")
            .bind(&self.id).bind(bot).bind(account.to_string()).bind(chat).bind(thread)
            .bind(outbound_id).bind(&self.prompt).bind(sqlx::types::Json(&self.markup))
            .bind(sqlx::types::Json(&self.choices)).execute(&mut **tx).await?;
        Ok(())
    }
}

pub(crate) async fn bind(
    tx: &mut Transaction<'_, Sqlite>,
    id: &str,
    message_id: &str,
) -> Result<()> {
    if !message_id.parse::<i64>().is_ok_and(|n| n > 0) {
        return Err(invalid("Telegram did not return a valid card message ID"));
    }
    let update = sqlx::query("UPDATE telegram_cards SET message_id=? WHERE id=? AND (message_id IS NULL OR message_id=?)")
        .bind(message_id).bind(id).bind(message_id).execute(&mut **tx).await?;
    if update.rows_affected() != 1 {
        return Err(AppError::Conflict(
            "Telegram card delivery binding changed".into(),
        ));
    }
    Ok(())
}

pub(crate) async fn discard(pool: &SqlitePool, id: &str) -> Result<()> {
    sqlx::query("DELETE FROM telegram_cards WHERE id=? AND message_id IS NULL")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

pub(crate) async fn resolve(
    pool: &SqlitePool,
    bot: &str,
    account: u64,
    chat: i64,
    thread: &str,
    message: i64,
    data: &str,
) -> Result<Option<Selection>> {
    let Some((id, _)) = data.strip_prefix("rd:").and_then(|s| s.split_once(':')) else {
        return Ok(None);
    };
    if data.len() > 64 || id.len() != 32 {
        return Ok(None);
    }
    let row = sqlx::query(
        "SELECT c.prompt,c.choices,m.channel_id FROM telegram_cards c
         LEFT JOIN channel_messages m ON m.id=c.outbound_id
         WHERE c.id=? AND c.bot_id=? AND c.account_id=? AND c.chat_id=? AND c.thread_id=? AND c.message_id=?
         AND (c.outbound_id IS NULL OR (m.direction='out' AND m.state='sent' AND m.bot_id=c.bot_id AND m.platform_message_id=c.message_id))",
    ).bind(id).bind(bot).bind(account.to_string()).bind(chat).bind(thread)
        .bind(message.to_string()).fetch_optional(pool).await?;
    let Some(row) = row else { return Ok(None) };
    let sqlx::types::Json(mut choices): sqlx::types::Json<BTreeMap<String, (String, String)>> =
        row.try_get("choices")?;
    Ok(match choices.remove(data) {
        Some((label, value)) => Some(Selection {
            card_id: id.to_owned(),
            channel_id: row.try_get("channel_id")?,
            prompt: row.try_get("prompt")?,
            label,
            value,
        }),
        None => None,
    })
}

#[cfg(test)]
#[path = "cards_tests.rs"]
mod tests;
