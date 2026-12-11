use serde_json::json;
use sqlx::sqlite::SqlitePoolOptions;

use super::*;

async fn pool() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    crate::db::run_migrations(&pool).await.unwrap();
    pool
}

fn event(kind: &str, subject: &str) -> NewEvent {
    NewEvent::system(kind, subject, json!({"keys": ["model"]}))
}

#[tokio::test]
async fn appended_rows_chain_and_list_newest_first() {
    let pool = pool().await;
    let first = record(&pool, event("config_changed", "config.toml"))
        .await
        .unwrap();
    let second = record(
        &pool,
        NewEvent {
            actor_kind: ActorKind::Bot,
            actor_id: "reviewer".into(),
            kind: "egress_new_host".into(),
            subject: "example.org:443".into(),
            detail: json!({"verdict": "new"}),
        },
    )
    .await
    .unwrap();
    assert!(second > first);

    let all = list(&pool, None, None, 10).await.unwrap();
    assert_eq!(
        all.iter().map(|e| e.seq).collect::<Vec<_>>(),
        [second, first]
    );
    assert_eq!(all[0].actor_kind, "bot");
    assert_eq!(all[0].detail, json!({"verdict": "new"}));

    let config_only = list(&pool, Some("config_changed"), None, 10).await.unwrap();
    assert_eq!(config_only.len(), 1);
    assert_eq!(config_only[0].subject, "config.toml");
    let older = list(&pool, None, Some(second), 10).await.unwrap();
    assert_eq!(older.len(), 1);

    assert_eq!(
        verify(&pool).await.unwrap(),
        Verification {
            rows: 2,
            broken_at: None
        }
    );
}

#[tokio::test]
async fn rows_cannot_be_changed() {
    let pool = pool().await;
    record(&pool, event("config_changed", "config.toml"))
        .await
        .unwrap();
    let refused = sqlx::query("UPDATE security_log SET subject = 'other'")
        .execute(&pool)
        .await;
    assert!(refused.is_err(), "an update must be refused");
}

#[tokio::test]
async fn a_removed_row_breaks_the_chain() {
    let pool = pool().await;
    for n in 0..3 {
        record(&pool, event("config_changed", &format!("file-{n}")))
            .await
            .unwrap();
    }
    let middle: i64 =
        sqlx::query_scalar("SELECT seq FROM security_log ORDER BY seq LIMIT 1 OFFSET 1")
            .fetch_one(&pool)
            .await
            .unwrap();
    sqlx::query("DELETE FROM security_log WHERE seq = ?1")
        .bind(middle)
        .execute(&pool)
        .await
        .unwrap();
    let found = verify(&pool).await.unwrap();
    assert_eq!(found.rows, 2);
    assert_eq!(found.broken_at, Some(middle + 1));
}

#[tokio::test]
async fn concurrent_appends_keep_one_chain() {
    let pool = SqlitePoolOptions::new()
        .max_connections(4)
        .connect("sqlite:file:security_log_concurrent?mode=memory&cache=shared")
        .await
        .unwrap();
    crate::db::run_migrations(&pool).await.unwrap();
    let writes = (0..8).map(|n| {
        let pool = pool.clone();
        tokio::spawn(async move {
            record(&pool, event("skills_changed", &format!("skill-{n}")))
                .await
                .unwrap()
        })
    });
    for write in writes {
        write.await.unwrap();
    }
    assert_eq!(
        verify(&pool).await.unwrap(),
        Verification {
            rows: 8,
            broken_at: None
        }
    );
}
