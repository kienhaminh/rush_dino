//! A task conversation is isolated. Only the saved operator source and a live
//! worker lease can authorize retrieval. A review can resolve only the submitted general references.
use super::*;
use crate::memory::scope::RecallScopes;
use rushdino_common::models::{Message, Role};

#[derive(PartialEq, Eq, Debug)]
enum Access {
    None,
    Channel(String),
    Scoped(Vec<String>),
}

#[derive(Default, Serialize, Deserialize)]
pub(crate) struct SharedEvidence(Vec<(String, String, i64, String)>);

impl TaskStore {
    async fn recall_access(&self, lease: &TaskLease, actor: &str) -> Result<Access> {
        let mut tx = self.pool.begin().await?;
        let task = lifecycle::leased(&mut tx, lease).await?;
        if task.assignee_bot_id != actor
            || task.origin != lease.task.origin
            || task.space_id != lease.task.space_id
            || task.execution_conversation_id != lease.task.execution_conversation_id
            || task.goal != lease.task.goal
        {
            return Err(access::denied());
        }
        let o = &task.origin;
        match o.channel.as_str() {
            "channel" => return Ok(Access::Channel(o.conversation_id.clone())),
            "group" => {
                let verified: bool = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM group_messages WHERE id=? AND group_id=? AND author='operator')"
                ).bind(&o.source_message_id).bind(&o.conversation_id).fetch_one(&mut *tx).await?;
                return Ok(if verified {
                    Access::Scoped(vec![format!("conversation:group:{}", o.conversation_id)])
                } else {
                    Access::None
                });
            }
            "desktop" => {}
            _ => return Ok(Access::None),
        }
        if !Self::verified_desktop(&mut tx, &task).await? {
            return Ok(Access::None);
        }
        let mut scopes = RecallScopes {
            bot: Some(actor.to_owned()),
            space: task.space_id,
        }
        .keys();
        if actor == o.reply_bot_id {
            scopes.push(format!("conversation:{}", o.conversation_id));
        }
        Ok(Access::Scoped(scopes))
    }

    pub(super) async fn verified_desktop(db: &mut SqliteConnection, task: &Task) -> Result<bool> {
        let o = &task.origin;
        if o.channel != "desktop"
            || o.requester_id != "local"
            || o.account_id.is_some()
            || o.thread_id.is_some()
        {
            return Ok(false);
        }
        // A moved, archived or shared file cannot inherit the old chat's access.
        Ok(sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM conversations c
             WHERE c.id=?1 AND c.kind='user' AND c.owner_id='local' AND c.parent_id IS NULL
             AND c.archived_at IS NULL AND (c.source='session' OR (c.source='desktop' AND c.id='desktop')
                OR (c.source='desktop_peer' AND c.id='desktop-peer:'||?3))
             AND EXISTS(SELECT 1 FROM messages WHERE id=?2 AND conversation_id=c.id AND role='user')
             AND ((?4 IS NULL AND NOT EXISTS(SELECT 1 FROM space_files WHERE conversation_id=c.id))
               OR EXISTS(SELECT 1 FROM space_files WHERE conversation_id=c.id AND space_id=?4
                  AND archived_at IS NULL AND group_id IS NULL)))"
        ).bind(&o.conversation_id).bind(&o.source_message_id).bind(&o.reply_bot_id)
            .bind(&task.space_id).fetch_one(db).await?)
    }

    // Resolve only the submitting turn's general references, with no search
    // or fallback to a newer version. The reviewer sees text alone.
    pub(crate) async fn review_evidence(
        &self,
        task: &Task,
        actor: &str,
        run: &str,
    ) -> Result<Vec<String>> {
        let mut tx = self.pool.begin().await?;
        let current = fetch(&mut tx, &task.task_id).await?;
        if current.revision != task.revision
            || current.origin != task.origin
            || current.space_id != task.space_id
            || current.reviewer_bot_id.as_deref() != Some(actor)
            || current.assignee_bot_id == actor
            || !Self::verified_desktop(&mut tx, &current).await?
        {
            return Ok(vec![]);
        }
        let refs: Option<Json<SharedEvidence>> = sqlx::query_scalar(
            "SELECT shared_evidence FROM task_reviews WHERE task_id=? AND revision=? AND review_run_id=?
             AND reviewer_bot_id=? AND mode='bot' AND claimed_until>unixepoch() AND shared_evidence IS NOT NULL
             AND approved_at IS NULL AND feedback IS NULL"
        ).bind(&task.task_id).bind(task.revision).bind(run).bind(actor).fetch_optional(&mut *tx).await?;
        let mut notes = Vec::new();
        if let Some(Json(SharedEvidence(items))) = refs {
            for (kind, id, version, digest) in items.into_iter().take(4) {
                let body: Option<String> = sqlx::query_scalar(
                    "SELECT content FROM memory_items WHERE scope='general' AND model_id IS NULL AND tool_name IS NULL AND kind=? AND id=? AND version=?"
                ).bind(kind).bind(id).bind(version).fetch_optional(&mut *tx).await?;
                if let Some(text) =
                    body.filter(|s| rushdino_common::digest::sha256_hex(s) == digest)
                {
                    notes.push(text.chars().take(480).collect());
                }
            }
        }
        Ok(notes)
    }

    pub(crate) async fn recall(
        &self,
        lease: &TaskLease,
        actor: &str,
        jev: Option<&crate::jev::JevClient>,
        pins: crate::pinned_instructions::PinnedInstructions,
        environment: crate::memory::unified::RecallEnvironment<'_>,
    ) -> Result<(Option<Message>, SharedEvidence)> {
        let mut evidence = SharedEvidence::default();
        let access = self.recall_access(lease, actor).await?;
        let message = match &access {
            Access::None => return Ok((None, evidence)),
            Access::Channel(id) => {
                crate::channel_memory::chat_memory(&self.pool, id, &lease.task.goal, jev).await?
            }
            Access::Scoped(scopes) => {
                let items = crate::memory::unified::relevant(
                    &self.pool,
                    scopes,
                    &lease.task.goal,
                    4,
                    jev,
                    true,
                    environment,
                )
                .await?;
                // Only a verified desktop source authorizes team and worker pins.
                // Read after any remote ranking so edits/forget take effect immediately.
                let instructions = if lease.task.origin.channel == "desktop" {
                    pins.applicable_for(actor, &lease.task.goal).await?
                } else {
                    Vec::new()
                };
                let mut notes: Vec<String> = Vec::new();
                let reviewing = lease.task.origin.channel == "desktop"
                    && lease.task.review_mode == ReviewMode::Bot;
                for pin in instructions.iter().take(4) {
                    if reviewing && pin.scope_owner.is_empty() && pin.text.chars().count() <= 480 {
                        evidence.0.push((
                            "pin".into(),
                            pin.id.clone(),
                            1,
                            rushdino_common::digest::sha256_hex(&pin.text),
                        ));
                    }
                }
                for item in items
                    .into_iter()
                    .take(4_usize.saturating_sub(instructions.len()))
                {
                    if reviewing
                        && item.scope == "general"
                        && item.model_id.is_none()
                        && item.tool_name.is_none()
                    {
                        evidence.0.push((
                            item.kind,
                            item.id,
                            item.version,
                            rushdino_common::digest::sha256_hex(&item.content),
                        ));
                    }
                    notes.push(item.content.chars().take(480).collect());
                }
                let mut sections = Vec::new();
                if let Some(body) = crate::pinned_instructions::render(&instructions) {
                    sections.push(crate::pinned_instructions::titled(&body));
                }
                if !notes.is_empty() {
                    sections.push(format!(
                        rushdino_common::prompt!(context.memory),
                        serde_json::json!(notes)
                    ));
                }
                if sections.is_empty() {
                    return Ok((None, evidence));
                }
                let mut msg = Message::new("task-memory", Role::User, sections.join("\n\n"));
                msg.is_ephemeral = Some(true);
                Some(msg)
            }
        };
        // The search uses a separate connection, so fence a racing revocation.
        if self.recall_access(lease, actor).await? != access {
            return Err(access::denied());
        }
        Ok((message, evidence))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn fixture() -> Result<(TaskStore, Task)> {
        let pool = rushdino_common::test_db::memory_pool().await?;
        sqlx::raw_sql(
            "INSERT INTO conversations(id,title,source,created_at,updated_at) VALUES('chat','Work','session','now','now');
             INSERT INTO messages(id,conversation_id,role,content,created_at) VALUES('request','chat','user','Research','now');
             INSERT INTO spaces(id,name,path) VALUES('work','Work','/work');
             INSERT INTO space_files(id,space_id,path,conversation_id,mission_id) VALUES('f','work','job.md','chat','space-file-f');"
        ).execute(&pool).await?;
        let store = TaskStore::new(Arc::new(pool));
        let task = store
            .create_task_with_files(
                NewTask {
                    origin: TaskOrigin {
                        channel: "desktop".into(),
                        conversation_id: "chat".into(),
                        requester_id: "local".into(),
                        account_id: None,
                        thread_id: None,
                        reply_bot_id: "source".into(),
                        source_message_id: "request".into(),
                    },
                    objective_key: "research".into(),
                    goal: "Research".into(),
                    assignee_bot_id: "worker".into(),
                    space_id: Some("work".into()),
                    due_at: None,
                },
                media::Files::default(),
                TaskSpec {
                    review_mode: Some(ReviewMode::Bot),
                    ..Default::default()
                },
            )
            .await?;
        Ok((store, task))
    }

    #[tokio::test]
    async fn review_only_resolves_unchanged_general_notes_seen_at_submission() {
        let (store, task) = fixture().await.unwrap();
        let lease = store
            .claim(&task.task_id, task.revision)
            .await
            .unwrap()
            .unwrap();
        let pool = store.pool.as_ref();
        sqlx::raw_sql(
            "INSERT INTO memory_lessons(id,scope,owner,content,provenance,updated_at) VALUES
            ('private-id','bot:worker','worker','Research private','test','now'),
            ('work-id','space:work','worker','Research Space','test','now'),
            ('shared-id','general','worker','Research shared','test','now')",
        )
        .execute(pool)
        .await
        .unwrap();
        use crate::pinned_instructions::{NewPin, PinScope, PinnedInstructions, TrustedPinSource};
        let pins = PinnedInstructions::new(store.pool.clone(), 2000);
        pins.create_scoped(
            NewPin {
                text: "Use the worker's private checklist.".into(),
                always_apply: Some(true),
                ..Default::default()
            },
            TrustedPinSource {
                bot_id: "worker".into(),
                message_id: "m1".into(),
                conversation_id: "personal".into(),
            },
            PinScope::Personal("worker".into()),
        )
        .await
        .unwrap();
        let (memory, evidence) = store
            .recall(&lease, "worker", None, pins, Default::default())
            .await
            .unwrap();
        let body = memory.unwrap().content;
        assert!(body.contains("Research private") && body.contains("Research shared"));
        assert!(body.contains("worker's private checklist"));
        assert!(!body.contains("private-id"));
        assert_eq!(evidence.0.len(), 1);
        store
            .complete_with_evidence(&lease, "My recommendation", Some(&evidence))
            .await
            .unwrap();
        let review = store
            .claim_review(&task.task_id, task.revision)
            .await
            .unwrap()
            .unwrap();
        let run = review.run_id.as_deref().unwrap();
        sqlx::query(
            "INSERT INTO memory_lessons(id,scope,owner,content,provenance,updated_at)
            VALUES('new','general','source','Research later','test','now')",
        )
        .execute(pool)
        .await
        .unwrap();
        assert_eq!(
            store.review_evidence(&review, "source", run).await.unwrap(),
            ["Research shared"]
        );
        assert!(store
            .review_evidence(&review, "worker", run)
            .await
            .unwrap()
            .is_empty());
        assert!(store
            .review_evidence(&review, "source", "wrong")
            .await
            .unwrap()
            .is_empty());
        sqlx::query("UPDATE memory_lessons SET version=version+1,content='Research changed' WHERE id='shared-id'").execute(pool).await.unwrap();
        assert!(store
            .review_evidence(&review, "source", run)
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn worker_scope_tracks_actor_origin_file_and_revision() {
        let (store, task) = fixture().await.unwrap();
        let lease = store
            .claim(&task.task_id, task.revision)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            store.recall_access(&lease, "worker").await.unwrap(),
            Access::Scoped(vec![
                "general".into(),
                "space:work".into(),
                "bot:worker".into()
            ])
        );
        assert!(store.recall_access(&lease, "source").await.is_err());
        sqlx::raw_sql(
            "INSERT INTO memory_lessons(id,scope,owner,content,provenance,updated_at) VALUES
            ('a','bot:source','source','Research secret','test','now'),
            ('b','bot:worker','worker','Research allowed','test','now'),
            ('c','space:work','source','Research project','test','now'),
            ('d','conversation:chat','source','Research chat','test','now'),
            ('e','space:other','source','Research other','test','now'),
            ('f','general','worker','Unrelated','test','now')",
        )
        .execute(store.pool.as_ref())
        .await
        .unwrap();
        let pins = crate::pinned_instructions::PinnedInstructions::new(store.pool.clone(), 2000);
        for text in ["Research methodology", "Video subtitles"] {
            pins.create(crate::pinned_instructions::NewPin {
                text: text.into(),
                ..Default::default()
            })
            .await
            .unwrap();
        }
        let msg = store
            .recall(&lease, "worker", None, pins, Default::default())
            .await
            .unwrap()
            .0
            .unwrap();
        assert_eq!(msg.is_ephemeral, Some(true));
        assert!(
            msg.content.contains("Research allowed") && msg.content.contains("Research project")
        );
        assert!(msg.content.contains("Research methodology"));
        for private in [
            "secret",
            "Research chat",
            "Research other",
            "Unrelated",
            "Video subtitles",
        ] {
            assert!(!msg.content.contains(private));
        }
        sqlx::query("UPDATE space_files SET archived_at='now'")
            .execute(store.pool.as_ref())
            .await
            .unwrap();
        assert_eq!(
            store.recall_access(&lease, "worker").await.unwrap(),
            Access::None
        );
        store
            .reassign_task(&task.task_id, task.revision, "source")
            .await
            .unwrap();
        assert!(store.recall_access(&lease, "worker").await.is_err());
    }
}
