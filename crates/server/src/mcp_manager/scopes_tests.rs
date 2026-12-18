use sqlx::sqlite::SqlitePoolOptions;

use super::*;

#[test]
fn deleting_sending_sharing_paying_and_access_changes_are_always_asked() {
    for tool in [
        "send_message",
        "sendMessage",
        "Forward Email",
        "delete_event",
        "trashThread",
        "share_file",
        "create_invite",
        "post-comment",
        "createPayment",
        "update_permissions",
        "revoke_token",
    ] {
        assert!(always_asks(tool), "{tool} is always asked");
    }
    for tool in [
        "create_draft",
        "update_draft",
        "create_label",
        "createEvent",
        "update_document",
        "search_threads",
        "postgres_query",
        "sender_stats",
    ] {
        assert!(!always_asks(tool), "{tool} may be remembered");
    }
}

async fn pool() -> Arc<SqlitePool> {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    Arc::new(pool)
}

#[tokio::test]
async fn a_yes_in_this_chat_covers_one_bot_one_tool_one_chat() {
    let scopes = ApprovalScopes::new(None);
    let tool = "gmail__create_draft";
    assert!(!scopes.allows("writer", Some("c1"), tool).await);
    assert!(
        scopes
            .remember(IN_THIS_CHAT, "writer", Some("c1"), tool)
            .await
    );
    assert!(scopes.allows("writer", Some("c1"), tool).await);
    assert!(!scopes.allows("writer", Some("c2"), tool).await);
    assert!(!scopes.allows("scout", Some("c1"), tool).await);
    assert!(
        !scopes
            .allows("writer", Some("c1"), "gmail__create_label")
            .await
    );
    assert!(!scopes.allows("writer", None, tool).await);
    // Nothing to keep it for without a chat, and "always" needs the database.
    assert!(!scopes.remember(IN_THIS_CHAT, "writer", None, tool).await);
    assert!(!scopes.remember(ALWAYS, "writer", Some("c1"), tool).await);
    assert!(!scopes.remember("allow", "writer", Some("c1"), tool).await);
}

#[tokio::test]
async fn always_is_a_grant_that_lasts_and_goes_when_removed() {
    let pool = pool().await;
    let scopes = ApprovalScopes::new(Some(Arc::clone(&pool)));
    let tool = "gmail__create_draft";
    assert!(scopes.remember(ALWAYS, "writer", Some("c1"), tool).await);
    // Another chat, and a fresh server with the same database.
    assert!(scopes.allows("writer", Some("c9"), tool).await);
    let restarted = ApprovalScopes::new(Some(Arc::clone(&pool)));
    assert!(restarted.allows("writer", None, tool).await);
    assert!(!restarted.allows("scout", None, tool).await);
    let grant = sandbox_grants::list(&pool, Some("writer")).await.unwrap();
    assert_eq!(grant[0].kind, "connector");
    assert_eq!(grant[0].granted_by, "operator");
    assert!(grant[0].last_used_at.is_some(), "a use is noted");
    sandbox_grants::revoke(&pool, "writer", GrantKind::Connector, tool)
        .await
        .unwrap();
    assert!(!restarted.allows("writer", None, tool).await);
}
