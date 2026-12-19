use super::*;

#[tokio::test]
async fn archive_then_compact_then_delete_preserving_result_thread_and_counts() {
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    sqlx::raw_sql(
        "INSERT INTO bot_tasks(id,title,status,created_at,updated_at,completed_at)
         SELECT value,value,'completed','2026-01-01','2026-01-01','2026-01-01T09:00:00+09:00'
         FROM json_each('[\"task\",\"kept\",\"reopened\"]');
         INSERT INTO bot_task_notes(id,task_id,author,body,created_at,reply_to_note_id) VALUES
          ('old','task','bot','draft','2026-01-01',NULL),
          ('parent','task','bot','result','2026-01-01',NULL),
          ('latest','task','bot','reply','2026-01-01','parent'),
          ('kept','kept','bot','draft','2026-01-01',NULL),
          ('other','kept','bot','result','2026-01-01',NULL);",
    )
    .execute(&pool)
    .await
    .unwrap();
    set_keep(&pool, "kept", true).await.unwrap();
    let start: DateTime<Utc> = "2026-01-01T00:00:00Z".parse().unwrap();
    let at = |d| start + chrono::Duration::days(d);
    let archived = || {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM bot_tasks WHERE archived_at IS NOT NULL")
            .fetch_one(&pool)
    };
    run_once(&pool, at(6)).await.unwrap();
    assert_eq!(archived().await.unwrap(), 0);
    run_once(&pool, at(7)).await.unwrap();
    assert_eq!(archived().await.unwrap(), 3);
    sqlx::query("UPDATE bot_tasks SET status='todo',completed_at=NULL WHERE id='reopened'")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(archived().await.unwrap(), 2);
    run_once(&pool, at(89)).await.unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM bot_task_notes")
            .fetch_one(&pool)
            .await
            .unwrap(),
        5
    );
    run_once(&pool, at(90)).await.unwrap();
    let remaining: Vec<String> = sqlx::query_scalar("SELECT id FROM bot_task_notes ORDER BY id")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(remaining, ["kept", "latest", "other", "parent"]);
    assert_eq!(run_once(&pool, at(179)).await.unwrap(), 0);
    assert_eq!(run_once(&pool, at(180)).await.unwrap(), 1);
    assert_eq!(run_once(&pool, at(180)).await.unwrap(), 0);
    assert_eq!(
        stats(&pool, at(180)).await.unwrap(),
        Stats {
            all: 1,
            ..Default::default()
        }
    );
}

#[tokio::test]
async fn policy_validation_and_utc_creation_windows() {
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    let p = Policy {
        archive_days: 1,
        trim_days: 2,
        delete_days: 3,
    };
    set_policy(&pool, p).await.unwrap();
    assert!(set_policy(&pool, Policy { trim_days: 3, ..p })
        .await
        .is_err());
    assert_eq!(policy(&pool).await.unwrap(), p);
    sqlx::raw_sql("INSERT INTO bot_tasks(id,title,status,created_at,updated_at,completed_at)
        SELECT value,value,'completed',date('2026-03-01',value),'2026-02-26','2026-02-26'
        FROM json_each('[\"-6 days\",\"-7 days\",\"-29 days\",\"-30 days\"]');
        INSERT INTO bot_tasks(id,title,status,created_at,updated_at) VALUES
        ('manual','manual','completed','2026-03-01','2026-03-01'),('open','open','todo','2026-03-01','2026-03-01');
        DELETE FROM bot_tasks WHERE id IN ('manual','open');").execute(&pool).await.unwrap();
    let now = "2026-03-01T12:00:00Z".parse().unwrap();
    assert_eq!(run_once(&pool, now).await.unwrap(), 4);
    assert_eq!(
        stats(&pool, now).await.unwrap(),
        Stats {
            today: 1,
            last7: 2,
            last30: 4,
            all: 5
        }
    );
}

#[tokio::test]
async fn preserves_linked_cards_until_their_work_is_settled() {
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    sqlx::raw_sql(
            "INSERT INTO bot_tasks(id,title,status,created_at,updated_at,completed_at)
             SELECT value,value,'completed','2026-01-01','2026-01-01','2026-01-01'
             FROM json_each('[\"parent\",\"dependency\",\"review\",\"assignment\"]');
             INSERT OR REPLACE INTO bot_task_confirmations(task_id,confirmed_by,confirmed_at)
             SELECT id,'manager','2026-01-01T00:00:00Z' FROM bot_tasks;
             INSERT INTO bot_tasks(id,title,status,parent_id,created_at,updated_at)
             VALUES ('child','child','in_progress','parent','2026-01-01','2026-01-01');
             INSERT INTO task_waits(task_id,owner,waiting_for,dependency_id,reason,state,created_at)
             VALUES ('child','bot','peer','dependency','proof','overdue','2026-01-01');
             INSERT INTO agent_messages(id,from_agent,to_agent,content,state,created_at)
             VALUES ('msg','bot','peer','work','processing','2026-01-01');
             UPDATE bot_tasks SET last_message_id='msg' WHERE id='assignment';
             INSERT INTO spaces(id,name,path) VALUES ('s','space','/space');
             INSERT INTO knowledge_revisions(space_id,path,revision,content) VALUES ('s','file','v','text');
             INSERT INTO document_reviews(id,space_id,path,revision,task_id,requested_by,reviewer,status,created_at)
             VALUES ('r','s','file','v','review','bot','peer','approved','2026-01-01');",
        )
        .execute(&pool)
        .await
        .unwrap();
    let now = "2026-12-08T00:00:00Z".parse().unwrap();
    assert_eq!(run_once(&pool, now).await.unwrap(), 0);
    sqlx::raw_sql(
        "UPDATE agent_messages SET state='processed' WHERE id='msg';
             UPDATE task_waits SET state='resumed' WHERE task_id='child';",
    )
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(run_once(&pool, now).await.unwrap(), 2);
}

#[tokio::test]
async fn preserves_disputes_and_unverified_results_including_their_notes() {
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    sqlx::raw_sql(
        "INSERT INTO bot_tasks(id,title,status,created_at,updated_at,completed_at)
         SELECT value,value,'completed','2026-01-01','2026-01-01','2026-01-01'
         FROM json_each('[\"pending\",\"recent\",\"dispute\",\"pr\",\"legacy_pr\"]');
         INSERT INTO bot_task_confirmations(task_id) VALUES ('pending');
         INSERT INTO bot_task_confirmations(task_id,confirmed_by,confirmed_at)
         VALUES ('recent','manager','2026-11-01');
         UPDATE bot_tasks SET labels_json='[\"Disputed\"]' WHERE id='dispute';
         UPDATE bot_tasks SET expected_proof='check https://github.com/org/project/pull/42' WHERE id='legacy_pr';
         INSERT INTO task_evidence(task_id,verification_pending,recorded_at)
         VALUES ('pr',1,'2026-01-01');
         INSERT INTO bot_task_notes(id,task_id,author,body,kind,created_at)
         SELECT id,id,'system','history','system_event','2026-01-01' FROM bot_tasks;"
    ).execute(&pool).await.unwrap();
    let now = "2026-12-08T00:00:00Z".parse().unwrap();
    assert_eq!(run_once(&pool, now).await.unwrap(), 0);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM bot_task_notes")
            .fetch_one(&pool)
            .await
            .unwrap(),
        5
    );
    sqlx::query("UPDATE task_evidence SET verification_pending=0 WHERE task_id='pr'")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(run_once(&pool, now).await.unwrap(), 1);
}
