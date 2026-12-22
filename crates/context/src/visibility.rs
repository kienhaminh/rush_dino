use std::collections::BTreeSet;

use rushdino_common::Result;
use sqlx::SqlitePool;

use crate::types::{AudienceKind, KgNode, ScopeKind, ViewerScope};

impl ViewerScope {
    pub fn is_visible(&self, node: &KgNode) -> bool {
        if self.granted_node_ids.contains(&node.id) {
            return true;
        }
        match self.audience.unwrap_or(AudienceKind::Team) {
            AudienceKind::Outside => node.scope_kind == ScopeKind::OutsideSafe,
            AudienceKind::Team => match node.scope_kind {
                ScopeKind::OutsideSafe | ScopeKind::Global | ScopeKind::Team => true,
                ScopeKind::Group => self.allowed_groups.contains(&node.scope_id),
                ScopeKind::Space => self.allowed_spaces.contains(&node.scope_id),
                ScopeKind::Channel => self.allowed_channels.contains(&node.scope_id),
                ScopeKind::Bot => false,
            },
            AudienceKind::Personal | AudienceKind::DesktopMain => match node.scope_kind {
                ScopeKind::OutsideSafe | ScopeKind::Global | ScopeKind::Team => true,
                ScopeKind::Group => self.allowed_groups.contains(&node.scope_id),
                ScopeKind::Space => self.allowed_spaces.contains(&node.scope_id),
                ScopeKind::Channel => self.allowed_channels.contains(&node.scope_id),
                ScopeKind::Bot => node.scope_id == self.bot_id,
            },
        }
    }

    /// Resolves the Space ID associated with a mission (`mission_folders` or `space_files`).
    async fn space_for_mission(pool: &SqlitePool, mission_id: &str) -> Result<Option<String>> {
        let mission = mission_id.trim();
        if mission.is_empty() {
            return Ok(None);
        }
        let space: Option<Option<String>> =
            sqlx::query_scalar("SELECT space_id FROM mission_folders WHERE mission_id = ?1")
                .bind(mission)
                .fetch_optional(pool)
                .await?;
        let resolved = match space {
            Some(inner) => inner,
            None => {
                sqlx::query_scalar("SELECT space_id FROM space_files WHERE mission_id = ?1 LIMIT 1")
                    .bind(mission)
                    .fetch_optional(pool)
                    .await?
            }
        };
        Ok(resolved.filter(|id| !id.trim().is_empty()))
    }

    /// Resolves the Space ID for a conversation, including `space_files`,
    /// `routine:<msg_id>`, `inbox-<bot>@<root>`, and `subagent:*`
    /// via `conversations.parent_id`.
    pub async fn space_for_conversation(
        pool: &SqlitePool,
        conversation_id: &str,
    ) -> Result<Option<String>> {
        let mut current = conversation_id.trim().to_owned();
        if current.is_empty() {
            return Ok(None);
        }
        let mut seen = BTreeSet::new();
        for _ in 0..5 {
            if !seen.insert(current.clone()) {
                return Ok(None);
            }
            if let Some(space) = Self::direct_space_for_chat(pool, &current).await? {
                return Ok(Some(space));
            }
            if let Some(msg_id) = current.strip_prefix("routine:") {
                let row: Option<(Option<String>, Option<String>)> = sqlx::query_as(
                    "SELECT mission_id, root_chat_conversation_id FROM agent_messages WHERE id = ?1",
                )
                .bind(msg_id)
                .fetch_optional(pool)
                .await?;
                if let Some((mission_id, root_chat)) = row {
                    if let Some(mission) = mission_id.as_deref() {
                        if let Some(space) = Self::space_for_mission(pool, mission).await? {
                            return Ok(Some(space));
                        }
                    }
                    if let Some(root) = root_chat.filter(|s| !s.trim().is_empty()) {
                        current = root;
                        continue;
                    }
                }
                return Ok(None);
            }
            if current.starts_with("subagent:") {
                let parent: Option<Option<String>> =
                    sqlx::query_scalar("SELECT parent_id FROM conversations WHERE id = ?1")
                        .bind(&current)
                        .fetch_optional(pool)
                        .await?;
                if let Some(Some(parent_id)) = parent {
                    let trimmed = parent_id.trim();
                    if !trimmed.is_empty() {
                        current = trimmed.to_owned();
                        continue;
                    }
                }
                return Ok(None);
            }
            if let Some((bot, root)) = current
                .strip_prefix("inbox-")
                .and_then(|rest| rest.split_once('@'))
            {
                let bot = bot.trim().to_ascii_lowercase().replace(' ', "-");
                let root = root.trim();
                if !root.is_empty() {
                    if let Some(space) = Self::direct_space_for_chat(pool, root).await? {
                        return Ok(Some(space));
                    }
                    if !bot.is_empty() {
                        let mission_id: Option<String> = sqlx::query_scalar(
                            "SELECT a.mission_id \
                             FROM agent_messages a \
                             WHERE lower(replace(a.to_agent, ' ', '-')) = ?1 \
                               AND a.root_chat_conversation_id = ?2 \
                               AND a.mission_id IS NOT NULL AND a.mission_id <> '' \
                             ORDER BY a.created_at DESC LIMIT 1",
                        )
                        .bind(&bot)
                        .bind(root)
                        .fetch_optional(pool)
                        .await?;
                        if let Some(mission) = mission_id.as_deref() {
                            if let Some(space) = Self::space_for_mission(pool, mission).await? {
                                return Ok(Some(space));
                            }
                        }
                    }
                    current = root.to_owned();
                    continue;
                }
            }
            return Ok(None);
        }
        Ok(None)
    }

    async fn direct_space_for_chat(
        pool: &SqlitePool,
        conversation_id: &str,
    ) -> Result<Option<String>> {
        let space: Option<String> = sqlx::query_scalar(
            "SELECT space_id FROM space_files WHERE conversation_id = ?1 LIMIT 1",
        )
        .bind(conversation_id)
        .fetch_optional(pool)
        .await?;
        Ok(space.filter(|id| !id.trim().is_empty()))
    }

    pub async fn load_for_turn(
        pool: &SqlitePool,
        bot_id: &str,
        audience: AudienceKind,
        mission_id: Option<&str>,
    ) -> Result<Self> {
        Self::load_for_turn_with_conversation(pool, bot_id, audience, mission_id, None).await
    }

    pub async fn load_for_turn_with_conversation(
        pool: &SqlitePool,
        bot_id: &str,
        audience: AudienceKind,
        mission_id: Option<&str>,
        conversation_id: Option<&str>,
    ) -> Result<Self> {
        let mut scope = Self {
            bot_id: bot_id.to_owned(),
            audience: Some(audience),
            ..Default::default()
        };
        if audience == AudienceKind::Outside {
            return Ok(scope);
        }

        let groups: Vec<String> =
            sqlx::query_scalar("SELECT group_id FROM group_members WHERE bot_id = ?1")
                .bind(bot_id)
                .fetch_all(pool)
                .await?;
        scope.allowed_groups.extend(groups);

        let mut resolved_space = None;
        if let Some(mission) = mission_id.filter(|s| !s.trim().is_empty()) {
            resolved_space = Self::space_for_mission(pool, mission).await?;
        }
        if resolved_space.is_none() {
            if let Some(conv) = conversation_id.filter(|s| !s.trim().is_empty()) {
                resolved_space = Self::space_for_conversation(pool, conv).await?;
            }
        }
        if let Some(space_id) = resolved_space {
            scope.allowed_spaces.insert(space_id);
        }

        let group_spaces: Vec<String> = sqlx::query_scalar(
            "SELECT DISTINCT g.space_id
             FROM group_chats g
             JOIN group_members m ON m.group_id = g.id
             WHERE m.bot_id = ?1 AND g.space_id IS NOT NULL AND g.space_id <> ''",
        )
        .bind(bot_id)
        .fetch_all(pool)
        .await?;
        scope.allowed_spaces.extend(group_spaces);

        let channels: Vec<String> =
            sqlx::query_scalar("SELECT DISTINCT channel_id FROM channel_seats WHERE bot_id = ?1")
                .bind(bot_id)
                .fetch_all(pool)
                .await?;
        scope.allowed_channels.extend(channels);

        let grants: Vec<String> = sqlx::query_scalar(
            "SELECT source_id FROM context_handoff_source_grants
             WHERE recipient_agent = ?1 AND revoked_at IS NULL",
        )
        .bind(bot_id)
        .fetch_all(pool)
        .await?;
        let grant_set: BTreeSet<String> = grants.into_iter().collect();
        scope.granted_node_ids.extend(grant_set);

        Ok(scope)
    }
}
