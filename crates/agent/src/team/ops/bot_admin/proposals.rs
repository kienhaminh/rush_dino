//! Approval is scoped to one direct operator chat and an immutable profile.
//! A proposal grants no new authority, including when relayed to Main.
use rushdino_common::{AppError, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::types::Json;
use uuid::Uuid;

use super::{current_request, BotAdmin, PersistTeammateInput, ToolExecutionContext};
use crate::team_ops::{validate_description, validate_display_name, validate_team_role};

#[derive(Serialize, Deserialize)]
struct Profile {
    slug: String,
    display_name: String,
    team_role: String,
    description: String,
    system_prompt: String,
}

fn scope_key(role: &str, scope: &str) -> String {
    let normalized = |s: &str| {
        s.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    };
    json!([normalized(role), normalized(scope)]).to_string()
}

impl Profile {
    fn decisions(&self, id: &str, approve: bool) -> [String; 2] {
        let name = &self.display_name;
        let role = &self.team_role;
        if approve {
            [
                format!("Create {name} as {role} [{id}]"),
                format!("Tạo {name} làm {role} [{id}]"),
            ]
        } else {
            [format!("Reject [{id}]"), format!("Từ chối [{id}]")]
        }
    }
    fn summary(&self, id: &str) -> Value {
        json!({"proposal_id":id,"profile":self,"approval":self.decisions(id,true),"rejection":self.decisions(id,false)})
    }
}

fn conflict() -> AppError {
    AppError::Conflict(
        "Proposal is unavailable or already decided. Check proposals in the original chat.".into(),
    )
}

impl BotAdmin {
    pub(crate) async fn propose(
        &self,
        ctx: &ToolExecutionContext,
        input: PersistTeammateInput,
    ) -> Result<Value> {
        let request = current_request(ctx)?;
        let mut profile = Profile {
            slug: input.name,
            display_name: validate_display_name(input.display_name.as_deref().unwrap_or_default())?,
            team_role: validate_team_role(input.team_role.as_deref().unwrap_or_default())?,
            description: validate_description(input.description.as_deref().unwrap_or_default())?,
            system_prompt: input.system_prompt.unwrap_or_default(),
        };
        profile.system_prompt = crate::system_prompt::editable_body(
            &profile.slug,
            Some(&profile.display_name),
            &profile.system_prompt,
        )?;
        if profile.description.is_empty() || profile.system_prompt.trim().is_empty() {
            return Err(AppError::Validation(
                "A specialist needs a recurring scope and instructions".into(),
            ));
        }
        let key = scope_key(&profile.team_role, &profile.description);
        if std::iter::once(self.manager.get_main())
            .chain(self.manager.list())
            .any(|bot| {
                bot.slug == profile.slug
                    || scope_key(
                        bot.team_role.as_deref().unwrap_or_default(),
                        &bot.description,
                    ) == key
            })
        {
            return Err(AppError::Conflict(
                "Check the existing bot with this slug or specialty".into(),
            ));
        }
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let id = Uuid::new_v4().to_string();
        let inserted=sqlx::query("INSERT INTO bot_proposals(proposal_id,scope_key,chat_id,actor_id,source_message_id,profile)
            VALUES(?,?,?,?,?,?) ON CONFLICT DO NOTHING")
            .bind(&id).bind(&key).bind(&request.conversation_id).bind(&ctx.actor_id).bind(&request.id).bind(Json(&profile))
            .execute(&mut *tx).await?;
        if inserted.rows_affected() == 0 {
            // Never disclose another private chat's name, instructions or decision ID.
            let existing: Option<String> = sqlx::query_scalar(
                "SELECT proposal_id FROM bot_proposals
                WHERE scope_key=? AND chat_id=? AND actor_id=? AND state='pending'",
            )
            .bind(key)
            .bind(&request.conversation_id)
            .bind(&ctx.actor_id)
            .fetch_optional(&mut *tx)
            .await?;
            tx.commit().await?;
            return Ok(json!({"duplicate":true,"proposal_id":existing}));
        }
        tx.commit().await?;
        Ok(profile.summary(&id))
    }

    pub(crate) async fn proposals(&self, ctx: &ToolExecutionContext) -> Result<Value> {
        let request = current_request(ctx)?;
        let rows: Vec<(String, Json<Profile>)> = sqlx::query_as(
            "SELECT proposal_id,profile FROM bot_proposals
            WHERE chat_id=? AND actor_id=? AND state='pending' ORDER BY created_at,proposal_id",
        )
        .bind(request.conversation_id)
        .bind(&ctx.actor_id)
        .fetch_all(self.pool.as_ref())
        .await?;
        let items = rows
            .into_iter()
            .map(|(id, Json(profile))| profile.summary(&id))
            .collect::<Vec<_>>();
        Ok(json!({"items":items}))
    }

    pub(crate) async fn decide_proposal(
        &self,
        ctx: &ToolExecutionContext,
        id: &str,
        approve: bool,
    ) -> Result<Value> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let request = current_request(ctx)?;
        let Json(profile): Json<Profile> = sqlx::query_scalar(
            "SELECT profile FROM bot_proposals WHERE proposal_id=? AND chat_id=?
            AND actor_id=? AND state='pending' AND source_message_id<>?",
        )
        .bind(id)
        .bind(&request.conversation_id)
        .bind(&ctx.actor_id)
        .bind(&request.id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(conflict)?;
        if !profile
            .decisions(id, approve)
            .iter()
            .any(|phrase| phrase == request.text.trim())
        {
            return Err(AppError::forbidden(
                "proposal_decision_required",
                "The operator must send one of the exact decision lines in this chat",
            ));
        }
        // Claim before the peer authorization review and bot creation. A crash
        // after this point requires reconciliation, never a replay of approval.
        sqlx::query("UPDATE bot_proposals SET state=?,decision_message_id=? WHERE proposal_id=?")
            .bind(if approve { "creating" } else { "rejected" })
            .bind(&request.id)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        if !approve {
            return Ok(json!({"rejected":true}));
        }
        // A changed or missing request is a terminal failure too. Never
        // leave an ordinary validation error holding the specialty reservation.
        let saved = async {
            let latest = current_request(ctx)?;
            if latest.id != request.id || latest.text != request.text {
                return Err(conflict());
            }
            self.create(
                ctx,
                PersistTeammateInput {
                    name: profile.slug,
                    display_name: Some(profile.display_name),
                    team_role: Some(profile.team_role),
                    description: Some(profile.description),
                    system_prompt: Some(profile.system_prompt),
                    ..Default::default()
                },
            )
            .await
        }
        .await;
        sqlx::query("UPDATE bot_proposals SET state=? WHERE proposal_id=? AND state='creating'")
            .bind(if saved.is_ok() { "created" } else { "failed" })
            .bind(id)
            .execute(self.pool.as_ref())
            .await?;
        Ok(json!(saved?))
    }

    /// Startup only. Reconcile the exact persisted bot without replaying a
    /// decision or invoking model review, creation or the bot greeting.
    pub(crate) async fn recover_proposals(pool: &sqlx::SqlitePool) -> Result<()> {
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
        let claims: Vec<(String, Json<Profile>)> =
            sqlx::query_as("SELECT proposal_id,profile FROM bot_proposals WHERE state='creating'")
                .fetch_all(&mut *tx)
                .await?;
        for (id, Json(profile)) in claims {
            let prompt = rushdino_common::bot_identity::identity_markdown(
                &profile.display_name,
                rushdino_common::bot_identity::instructions_body(
                    &profile.slug,
                    Some(&profile.display_name),
                    &profile.system_prompt,
                ),
            );
            sqlx::query(
                "UPDATE bot_proposals SET state=CASE WHEN EXISTS(
                    SELECT 1 FROM bots WHERE is_main=0 AND slug=? AND display_name=?
                    AND team_role=? AND description=? AND system_prompt=?
                ) THEN 'created' ELSE 'failed' END WHERE proposal_id=? AND state='creating'",
            )
            .bind(profile.slug)
            .bind(profile.display_name)
            .bind(profile.team_role)
            .bind(profile.description)
            .bind(prompt)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn recovery_consumes_approval_only_for_an_exact_saved_profile() {
        let pool = rushdino_common::test_db::memory_pool().await.unwrap();
        for slug in ["exact", "changed", "missing"] {
            let profile = Profile {
                slug: slug.into(),
                display_name: "Mai".into(),
                team_role: "Editor".into(),
                description: slug.into(),
                system_prompt: "# Identity\nYou are Mai.\n\nVerify sources.".into(),
            };
            sqlx::query("INSERT INTO bot_proposals(proposal_id,scope_key,chat_id,actor_id,source_message_id,profile,state,decision_message_id)
                VALUES(?1,?1,'desktop','main','message',?2,'creating',?1)")
                .bind(slug).bind(Json(&profile)).execute(&pool).await.unwrap();
            if slug != "missing" {
                let body = if slug == "exact" {
                    "Verify sources."
                } else {
                    "Different duties."
                };
                sqlx::query(
                    "INSERT INTO bots(id,slug,display_name,team_role,description,system_prompt)
                    VALUES(?3,?1,'Mai','Editor',?1,?2)",
                )
                .bind(slug)
                .bind(rushdino_common::bot_identity::identity_markdown(
                    "Mai", body,
                ))
                .bind(Uuid::new_v4().to_string())
                .execute(&pool)
                .await
                .unwrap();
            }
        }
        assert!(
            sqlx::query("UPDATE bot_proposals SET profile='{}' WHERE proposal_id='changed'")
                .execute(&pool)
                .await
                .is_err()
        );
        BotAdmin::recover_proposals(&pool).await.unwrap();
        BotAdmin::recover_proposals(&pool).await.unwrap();
        let states: Vec<String> =
            sqlx::query_scalar("SELECT state FROM bot_proposals ORDER BY proposal_id")
                .fetch_all(&pool)
                .await
                .unwrap();
        assert_eq!(states, ["failed", "created", "failed"]);
    }
}
