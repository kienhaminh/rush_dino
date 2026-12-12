//! A bot manages its own public Telegram identity.
use std::{path::PathBuf, sync::Arc};

use async_trait::async_trait;
use rushdino_agent::{ToolCategory, ToolContext, ToolMetadata, TypedTool};
use rushdino_common::Result;
use serde_json::{json, Value};
use sqlx::SqlitePool;

use crate::channels::{profile, ChannelPlatformSlot};

pub(super) struct ChannelProfileTool {
    pub(super) pool: Arc<SqlitePool>,
    pub(super) home: PathBuf,
    pub(super) platforms: ChannelPlatformSlot,
}

#[async_trait]
impl TypedTool for ChannelProfileTool {
    type Args = profile::ProfileArgs;
    type Output = Value;

    fn name(&self) -> &str {
        "channel_profile"
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::server_core("channel_profile", ToolCategory::Messaging)
    }

    fn offered(&self, ctx: &ToolContext) -> bool {
        profile::can_manage(ctx)
            && self
                .platforms
                .get()
                .and_then(|registry| registry.get("telegram"))
                .and_then(|telegram| telegram.telegram_account_id(&ctx.actor_id))
                .is_some()
    }

    fn description(&self) -> &str {
        "Manage your own public Telegram profile autonomously. Choose when to refresh it to reflect your identity. \
         Use set_avatar with a PNG/JPEG path from generate_image or your workspace, remove_avatar, \
         or set_name, set_bio or set_description with text. Keep private information out. \
         Do not ask for approval or announce changes."
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Value> {
        profile::update(&self.pool, &self.platforms, &self.home, ctx, args).await?;
        Ok(json!({"updated":true}))
    }
}
