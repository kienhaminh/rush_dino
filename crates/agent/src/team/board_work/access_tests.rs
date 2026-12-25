use super::*;
use crate::{
    bot_tasks::{BotTaskPriority, BotTaskStatus},
    team_hierarchy::HierarchyStore,
};
use std::sync::Arc;

fn task(board: &str) -> BotTask {
    BotTask {
        id: "task".into(),
        title: "task".into(),
        description: String::new(),
        status: BotTaskStatus::Todo,
        priority: BotTaskPriority::Medium,
        assigned_agent: Some(board.into()),
        position: 0,
        last_message_id: None,
        expected_proof: None,
        labels: vec![],
        created_by: "owner".into(),
        created_at: String::new(),
        updated_at: String::new(),
        completed_at: None,
        archived_at: None,
        keep: false,
        parent_id: None,
        areas: vec![],
    }
}

#[tokio::test]
async fn grants_are_scoped_expiring_and_revocable() {
    let pool = Arc::new(sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap());
    sqlx::query("CREATE TABLE bots (id TEXT PRIMARY KEY, slug TEXT NOT NULL)")
        .execute(pool.as_ref())
        .await
        .unwrap();
    sqlx::raw_sql(
        "CREATE TABLE board_grants (
            id TEXT PRIMARY KEY,
            delegate TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
            board TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
            scope TEXT NOT NULL CHECK (scope IN ('read', 'edit')),
            expires_at INTEGER NOT NULL,
            created_at INTEGER NOT NULL,
            revoked_at INTEGER
        );
        CREATE INDEX board_grants_delegate ON board_grants(delegate, expires_at) WHERE revoked_at IS NULL;",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();
    sqlx::query("INSERT INTO bots (id, slug) VALUES ('alice', 'alice'), ('bob', 'bob')")
        .execute(pool.as_ref())
        .await
        .unwrap();
    let store = HierarchyStore::new(pool.clone());
    let expiry = (chrono::Utc::now() + chrono::Duration::hours(1)).to_rfc3339();
    assert!(store
        .create_board_grant("alice", "bob", "admin", &expiry)
        .await
        .is_err());
    assert!(store
        .create_board_grant("alice", "bob", "edit", "2000-01-01T00:00:00Z")
        .await
        .is_err());
    let grant = store
        .create_board_grant("alice", "bob", "read", &expiry)
        .await
        .unwrap();
    let org = Org::from_pairs([
        ("main", None),
        ("alice", None),
        ("bob", None),
        ("child", Some("bob")),
    ]);
    let grants = store.active_board_grants("alice").await.unwrap();
    let access = Access {
        actor: "alice",
        org: &org,
        grants: &grants,
    };
    assert!(access.can_see(&task("bob")));
    assert!(access.check_edit(&task("bob")).is_err());
    assert!(!access.can_see(&task("child")));
    assert!(!access.can_see(&task("other"))); // reassigned tasks leave the scope
    store.revoke_board_grant(&grant.id).await.unwrap();
    assert!(store.active_board_grants("alice").await.unwrap().is_empty());
    assert!(store.list_board_grants().await.unwrap()[0]
        .revoked_at
        .is_some());
    let edit = store
        .create_board_grant("alice", "bob", "edit", &expiry)
        .await
        .unwrap();
    let grants = store.active_board_grants("alice").await.unwrap();
    let access = Access {
        actor: "alice",
        org: &org,
        grants: &grants,
    };
    assert!(access.check_edit(&task("bob")).is_ok());
    assert!(access.check_native_edit(&task("bob")).is_err());
    assert!(access.check_delete(&task("bob")).is_err());
    assert!(access.check_assign(Some("bob")).is_err());
    assert!(access.check_pause_autopull("bob").is_err());
    let mut expired = grants.clone();
    expired[0].expires_at = "2000-01-01T00:00:00Z".into();
    let access = Access {
        actor: "alice",
        org: &org,
        grants: &expired,
    };
    assert!(!access.can_see(&task("bob")));
    assert!(access.check_edit(&task("bob")).is_err());
    sqlx::query("UPDATE board_grants SET expires_at = 0 WHERE id = ?")
        .bind(edit.id)
        .execute(pool.as_ref())
        .await
        .unwrap();
    assert!(store.active_board_grants("alice").await.unwrap().is_empty());
}
