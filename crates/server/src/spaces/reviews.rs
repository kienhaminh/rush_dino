//! Review requests pin an immutable document revision and a task.
use rushdino_common::{AppError, Result};
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

use super::{clean_path, now_iso, SpaceStore};

impl SpaceStore {
    /// A read alone never archives a private file. Only an explicit review pins bytes.
    pub(crate) fn document_read(mut value: Value) -> Value {
        let file = &mut value["file"];
        if file["path"]
            .as_str()
            .is_some_and(|path| path.to_ascii_lowercase().ends_with(".md"))
            && file["truncated"].as_bool() == Some(false)
        {
            if let Some(content) = file["content"].as_str() {
                file["revision"] = json!(rushdino_common::digest::sha256_hex(content.as_bytes()));
            }
        }
        value
    }

    pub(crate) async fn read_document_revision(
        &self,
        space: &str,
        path: &str,
        revision: &str,
        actor: &str,
    ) -> Result<Value> {
        let path = clean_path(path)?;
        self.get(space).await?;
        let main = rushdino_common::bot_identity::main_id(self.pool()).await?;
        let content: Option<String> = sqlx::query_scalar(
            "SELECT k.content FROM knowledge_revisions k WHERE k.space_id=? AND k.path=? AND k.revision=? AND EXISTS (SELECT 1 FROM document_reviews r WHERE r.space_id=k.space_id AND r.path=k.path AND r.revision=k.revision AND (r.requested_by=? OR r.reviewer=? OR ?=1))",
        )
        .bind(space)
        .bind(&path)
        .bind(revision)
        .bind(actor)
        .bind(actor)
        .bind(actor == main || actor == "operator")
        .fetch_optional(self.pool())
        .await?;
        let content = content.ok_or_else(|| AppError::NotFound("Document revision".into()))?;
        Ok(json!({"path":path,"revision":revision,"content":content}))
    }

    pub(crate) async fn request_document_review(
        &self,
        space: &str,
        path: &str,
        revision: &str,
        task: &str,
        requester: &str,
        reviewer: &str,
    ) -> Result<Value> {
        let path = clean_path(path)?;
        let read = Self::document_read(self.read(space, &path).await?);
        let content = read["file"]["content"]
            .as_str()
            .filter(|_| {
                path.to_ascii_lowercase().ends_with(".md")
                    && read["file"]["truncated"] == false
                    && read["file"]["revision"] == revision
            })
            .ok_or_else(|| {
                AppError::Conflict(
                    "read the current complete Markdown file before requesting review".into(),
                )
            })?;
        let task_row = sqlx::query("SELECT assigned_agent,created_by FROM bot_tasks WHERE id=?")
            .bind(task)
            .fetch_optional(self.pool())
            .await?
            .ok_or_else(|| AppError::NotFound("Task".into()))?;
        let main = rushdino_common::bot_identity::main_id(self.pool()).await?;
        if requester != main
            && requester != "operator"
            && task_row
                .get::<Option<String>, _>("assigned_agent")
                .as_deref()
                != Some(requester)
            && task_row.get::<String, _>("created_by") != requester
        {
            return Err(AppError::forbidden(
                "outside_your_branch",
                "only the task assignee, creator or Main can request this review",
            ));
        }
        let reviewer_exists: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM bots WHERE id=?)")
                .bind(reviewer)
                .fetch_one(self.pool())
                .await?;
        if !reviewer_exists {
            return Err(AppError::NotFound("Reviewer bot".into()));
        }
        let mut tx = self.pool().begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query("INSERT OR IGNORE INTO knowledge_revisions(space_id,path,revision,content) VALUES (?,?,?,?)")
            .bind(space).bind(&path).bind(revision).bind(content).execute(&mut *tx).await?;
        let id = Uuid::new_v4().to_string();
        sqlx::query("INSERT INTO document_reviews(id,space_id,path,revision,task_id,requested_by,reviewer,created_at) VALUES(?,?,?,?,?,?,?,?)")
            .bind(&id).bind(space).bind(&path).bind(revision).bind(task).bind(requester).bind(reviewer).bind(now_iso()).execute(&mut *tx).await?;
        tx.commit().await?;
        self.document_review(space, &id).await
    }

    pub(crate) async fn decide_document_review(
        &self,
        space: &str,
        id: &str,
        actor: &str,
        decision: &str,
        comment: Option<&str>,
    ) -> Result<Value> {
        if !matches!(decision, "approved" | "changes_requested") {
            return Err(AppError::Validation(
                "decision must be approved or changes_requested".into(),
            ));
        }
        let row =
            sqlx::query("SELECT reviewer,status FROM document_reviews WHERE space_id=? AND id=?")
                .bind(space)
                .bind(id)
                .fetch_optional(self.pool())
                .await?
                .ok_or_else(|| AppError::NotFound("Document review".into()))?;
        if row.get::<String, _>("reviewer") != actor {
            return Err(AppError::forbidden(
                "reviewer_required",
                "only the named reviewer can decide this review",
            ));
        }
        if row.get::<String, _>("status") != "pending" {
            return Err(AppError::Conflict("review already decided".into()));
        }
        let updated = sqlx::query("UPDATE document_reviews SET status=?,comment=?,decided_at=? WHERE space_id=? AND id=? AND reviewer=? AND status='pending'")
            .bind(decision).bind(comment).bind(now_iso()).bind(space).bind(id).bind(actor).execute(self.pool()).await?;
        if updated.rows_affected() != 1 {
            return Err(AppError::Conflict("review already decided".into()));
        }
        self.document_review(space, id).await
    }

    async fn document_review(&self, space: &str, id: &str) -> Result<Value> {
        let row = sqlx::query("SELECT id,path,revision,task_id,requested_by,reviewer,status,comment,created_at,decided_at FROM document_reviews WHERE space_id=? AND id=?")
            .bind(space).bind(id).fetch_optional(self.pool()).await?.ok_or_else(|| AppError::NotFound("Document review".into()))?;
        let path: String = row.get("path");
        let revision: String = row.get("revision");
        let current = match self.read(space, &path).await {
            Ok(value) if value["file"]["truncated"].as_bool() == Some(false) => value["file"]
                ["content"]
                .as_str()
                .map(|s| rushdino_common::digest::sha256_hex(s.as_bytes())),
            _ => None,
        };
        Ok(
            json!({"id":row.get::<String,_>("id"),"spaceId":space,"path":path,"revision":revision,"taskId":row.get::<String,_>("task_id"),"requestedBy":row.get::<String,_>("requested_by"),"reviewer":row.get::<String,_>("reviewer"),"status":row.get::<String,_>("status"),"comment":row.get::<Option<String>,_>("comment"),"createdAt":row.get::<String,_>("created_at"),"decidedAt":row.get::<Option<String>,_>("decided_at"),"currentRevision":current,"isCurrent":current.as_deref()==Some(revision.as_str())}),
        )
    }

    pub(crate) async fn list_document_reviews(
        &self,
        space: &str,
        path: &str,
        actor: &str,
    ) -> Result<Vec<Value>> {
        let path = clean_path(path)?;
        self.get(space).await?;
        let main = rushdino_common::bot_identity::main_id(self.pool()).await?;
        let ids: Vec<String> = sqlx::query_scalar(
            "SELECT id FROM document_reviews WHERE space_id=? AND path=? AND (requested_by=? OR reviewer=? OR ?=1) ORDER BY created_at,id",
        )
        .bind(space)
        .bind(path)
        .bind(actor)
        .bind(actor)
        .bind(actor == main || actor == "operator")
        .fetch_all(self.pool())
        .await?;
        let mut reviews = Vec::with_capacity(ids.len());
        for id in ids {
            reviews.push(self.document_review(space, &id).await?);
        }
        Ok(reviews)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[tokio::test]
    async fn review_pins_bytes_and_limits_access_and_decisions() {
        let home = tempfile::tempdir().unwrap();
        let runtime = home.path().join("runtime");
        std::fs::create_dir(&runtime).unwrap();
        let pool = Arc::new(
            rushdino_common::db::open_and_migrate(&home.path().join("db.sqlite"))
                .await
                .unwrap(),
        );
        sqlx::query("INSERT INTO bots (id,slug,is_main) VALUES ('aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa','author',0),('bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb','reviewer',0),('cccccccc-cccc-4ccc-8ccc-cccccccccccc','other',0)").execute(pool.as_ref()).await.unwrap();
        sqlx::query("INSERT INTO bot_tasks(id,title,assigned_agent,created_by,created_at,updated_at) VALUES ('task','Task','aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa','aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa','now','now')").execute(pool.as_ref()).await.unwrap();
        let store = SpaceStore::new(pool, runtime);
        let space = store.create("review").await.unwrap();
        let path = std::path::Path::new(&space.path).join("report.md");
        std::fs::write(&path, "first version").unwrap();
        let read = SpaceStore::document_read(store.read(&space.id, "report.md").await.unwrap());
        let copies: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM knowledge_revisions WHERE space_id=?")
                .bind(&space.id)
                .fetch_one(store.pool())
                .await
                .unwrap();
        assert_eq!(copies, 0);
        let revision = read["file"]["revision"].as_str().unwrap();
        assert!(store
            .request_document_review(
                &space.id,
                "report.md",
                revision,
                "task",
                "cccccccc-cccc-4ccc-8ccc-cccccccccccc",
                "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb"
            )
            .await
            .is_err());
        assert!(store
            .request_document_review(
                &space.id,
                "report.md",
                "missing",
                "task",
                "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
                "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb"
            )
            .await
            .is_err());
        let review = store
            .request_document_review(
                &space.id,
                "report.md",
                revision,
                "task",
                "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
                "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb",
            )
            .await
            .unwrap();
        let id = review["id"].as_str().unwrap();
        assert_eq!(review["isCurrent"], true);
        assert!(store
            .read_document_revision(
                &space.id,
                "report.md",
                revision,
                "cccccccc-cccc-4ccc-8ccc-cccccccccccc"
            )
            .await
            .is_err());
        assert!(store
            .list_document_reviews(
                &space.id,
                "report.md",
                "cccccccc-cccc-4ccc-8ccc-cccccccccccc"
            )
            .await
            .unwrap()
            .is_empty());
        assert!(store
            .decide_document_review(
                &space.id,
                id,
                "cccccccc-cccc-4ccc-8ccc-cccccccccccc",
                "approved",
                None
            )
            .await
            .is_err());
        std::fs::write(&path, "second version").unwrap();
        assert_eq!(
            store
                .read_document_revision(
                    &space.id,
                    "report.md",
                    revision,
                    "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb"
                )
                .await
                .unwrap()["content"],
            "first version"
        );
        let decided = store
            .decide_document_review(
                &space.id,
                id,
                "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb",
                "approved",
                Some("checked"),
            )
            .await
            .unwrap();
        assert_eq!(decided["isCurrent"], false);
        assert_eq!(decided["status"], "approved");
        assert!(store
            .decide_document_review(
                &space.id,
                id,
                "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb",
                "changes_requested",
                None
            )
            .await
            .is_err());
        std::fs::remove_file(path).unwrap();
        assert_eq!(
            store
                .list_document_reviews(
                    &space.id,
                    "report.md",
                    "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa"
                )
                .await
                .unwrap()[0]["isCurrent"],
            false
        );
    }
}
