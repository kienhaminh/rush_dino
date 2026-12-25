//! Profile changes use the calling bot's linked account and never enter the message outbox.
use super::{attachment::AttachmentArgs, ChannelPlatformSlot};
use crate::telegram::{TelegramMediaKind, TelegramMediaSource};
use rushdino_agent::{caller::TurnAuthority, channel_turn::channel_of_context, ToolContext};
use rushdino_common::{AppError, Result};
use schemars::JsonSchema;
use serde::Deserialize;
use sqlx::SqlitePool;
use std::{io::Cursor, path::Path};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProfileArgs {
    action: Action,
    /// Public name (1–64 characters), bio (0–120), or description (0–512).
    text: Option<String>,
    /// Local PNG or JPEG for set_avatar. A square image works best.
    path: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Action {
    SetName,
    SetBio,
    SetDescription,
    SetAvatar,
    RemoveAvatar,
}

pub(crate) enum ProfileChange {
    Name(String),
    Description(String),
    ShortDescription(String),
    Photo(Vec<u8>),
    RemovePhoto,
}

pub(crate) fn can_manage(ctx: &ToolContext) -> bool {
    !ctx.actor_id.trim().is_empty()
        && ctx.turn != TurnAuthority::Background
        && !ctx.channel_group
        && ctx.channel_receipt_id.is_none()
        && ctx.telegram_card_dm_id.is_none()
        && channel_of_context(ctx).is_none()
        && !ctx
            .root_chat
            .as_ref()
            .is_some_and(|root| root.conversation_id.starts_with("routine:"))
}

fn invalid(message: &str) -> AppError {
    AppError::Validation(message.into())
}

fn avatar(bytes: Vec<u8>) -> Result<Vec<u8>> {
    let bad = || invalid("Choose a valid PNG or JPEG avatar up to 4096 pixels per side");
    let format = image::guess_format(&bytes).map_err(|_| bad())?;
    if !matches!(format, image::ImageFormat::Png | image::ImageFormat::Jpeg) {
        return Err(bad());
    }
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    // Re-encode pixels so metadata and trailing bytes never become public.
    let image = reader.decode().map_err(|_| bad())?;
    let square = image
        .resize_to_fill(640, 640, image::imageops::FilterType::Triangle)
        .to_rgb8();
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 90)
        .encode_image(&square)
        .map_err(|_| bad())?;
    Ok(jpeg)
}

async fn prepare(home: &Path, ctx: &ToolContext, args: ProfileArgs) -> Result<ProfileChange> {
    match (args.action, args.text, args.path) {
        (Action::SetAvatar, None, Some(path)) => {
            let media = AttachmentArgs {
                kind: TelegramMediaKind::Photo,
                path: Some(path),
                url: None,
                file_id: None,
            }
            .prepare(home, ctx, "")
            .await?;
            let TelegramMediaSource::Upload { bytes, .. } = media.source else {
                return Err(invalid("Avatar requires a local image"));
            };
            let jpeg = tokio::task::spawn_blocking(move || avatar(bytes))
                .await
                .map_err(|_| invalid("Could not process avatar"))??;
            Ok(ProfileChange::Photo(jpeg))
        }
        (Action::RemoveAvatar, None, None) => Ok(ProfileChange::RemovePhoto),
        (action, Some(text), None) => {
            let text = text.trim().to_owned();
            let len = text.chars().count();
            match action {
                Action::SetName
                    if (1..=64).contains(&len) && !text.chars().any(char::is_control) =>
                {
                    Ok(ProfileChange::Name(text))
                }
                Action::SetBio if len <= 120 => Ok(ProfileChange::ShortDescription(text)),
                Action::SetDescription if len <= 512 => Ok(ProfileChange::Description(text)),
                _ => Err(invalid("Invalid profile text or length")),
            }
        }
        _ => Err(invalid("Unexpected fields for this profile action")),
    }
}

pub(crate) async fn update(
    pool: &SqlitePool,
    platforms: &ChannelPlatformSlot,
    home: &Path,
    ctx: &ToolContext,
    args: ProfileArgs,
) -> Result<()> {
    if !can_manage(ctx) {
        return Err(invalid("Profile changes are unavailable in this turn"));
    }
    let bot = &ctx.actor_id;
    let unavailable = || invalid("This bot has no active Telegram account");
    let telegram = platforms
        .get()
        .and_then(|p| p.get("telegram"))
        .ok_or_else(unavailable)?;
    let change = prepare(home, ctx, args).await?;
    let name = match &change {
        ProfileChange::Name(name) => Some(name.clone()),
        _ => None,
    };
    let username: Option<String> = sqlx::query_scalar(
        "SELECT bot_username FROM bot_telegram_connections WHERE agent_id=? AND enabled=1",
    )
    .bind(bot)
    .fetch_optional(pool)
    .await?
    .ok_or_else(unavailable)?;
    rushdino_agent::tracing::scope::record_bot_service(bot, "telegram").await;
    telegram.update_profile(bot, change).await?;
    if let Some(name) = name {
        sqlx::query("UPDATE bot_telegram_connections SET bot_display_name=? WHERE agent_id=? AND enabled=1 AND bot_username IS ?")
            .bind(name).bind(bot).bind(username).execute(pool).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delegated_channel_and_read_only_turns_cannot_publish() {
        let mut ctx = ToolContext {
            actor_id: "sales".into(),
            ..Default::default()
        };
        assert!(can_manage(&ctx));
        for origin in ["channel-vip", "routine:pending"] {
            ctx.root_chat = Some(rushdino_agent::RootChat {
                conversation_id: origin.into(),
                session_id: None,
            });
            assert!(!can_manage(&ctx));
        }
        ctx.root_chat = None;
        ctx.turn = TurnAuthority::Background;
        assert!(!can_manage(&ctx));
    }

    #[test]
    fn cannot_supply_a_target_account() {
        for key in ["bot_id", "agent_id", "token", "chat_id"] {
            let args = serde_json::json!({"action":"set_name","text":"Someone", (key):"other"});
            assert!(serde_json::from_value::<ProfileArgs>(args).is_err());
        }
    }
}
