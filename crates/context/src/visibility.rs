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

    pub async fn load_for_turn(
        pool: &SqlitePool,
        bot_id: &str,
        audience: AudienceKind,
        mission_id: Option<&str>,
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

        if let Some(mission) = mission_id.filter(|s| !s.trim().is_empty()) {
            let space: Option<Option<String>> =
                sqlx::query_scalar("SELECT space_id FROM mission_folders WHERE mission_id = ?1")
                    .bind(mission)
                    .fetch_optional(pool)
                    .await?;
            if let Some(Some(space_id)) = space {
                if !space_id.trim().is_empty() {
                    scope.allowed_spaces.insert(space_id);
                }
            }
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
