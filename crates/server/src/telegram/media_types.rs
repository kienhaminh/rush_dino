//! Native media a bot can deliver through Telegram.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(rename_all = "snake_case")]
pub(crate) enum TelegramMediaKind {
    Photo,
    Video,
    Animation,
    Audio,
    Voice,
    Document,
    Sticker,
    VideoNote,
}

impl TelegramMediaKind {
    pub fn supports_caption(self) -> bool {
        !matches!(self, Self::Sticker | Self::VideoNote)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Photo => "photo",
            Self::Video => "video",
            Self::Animation => "animation",
            Self::Audio => "audio",
            Self::Voice => "voice",
            Self::Document => "document",
            Self::Sticker => "sticker",
            Self::VideoNote => "video_note",
        }
    }
}

#[derive(Debug)]
pub(crate) struct TelegramMedia {
    pub kind: TelegramMediaKind,
    pub source: TelegramMediaSource,
}

#[derive(Debug)]
pub(crate) enum TelegramMediaSource {
    Url(String),
    FileId(String),
    Upload { filename: String, bytes: Vec<u8> },
}
