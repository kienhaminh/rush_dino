use super::*;
use std::sync::Arc;

const FIXTURE: &str = r#"
INSERT OR IGNORE INTO conversations(id,title,source,created_at,updated_at)
VALUES('desktop','Home','desktop','now','now');
INSERT INTO runtime_runs(id,kind,state,conversation_id,title,provider,model,created_at,updated_at)
VALUES('run','assistant','completed','desktop','Save','test','test','now','now');
INSERT INTO messages(id,conversation_id,role,content,created_at)
VALUES('run','desktop','user','Save it','now');
INSERT INTO spaces(id,name,path) VALUES('00000000-0000-4000-8000-000000000001','My Space','');
INSERT INTO space_local_grants(space_id,token_hash)
VALUES('00000000-0000-4000-8000-000000000001','grant');
INSERT INTO space_local_entries(space_id,local_id,path,kind,modified_at)
VALUES('00000000-0000-4000-8000-000000000001','file','dir/A [B].md','text','v1');
INSERT INTO space_local_jobs(id,space_id,operation_id,local_id,path,size,modified_at,
    grant_hash,state,result,kind,actor,conversation,origin_run_id,edit_file_id)
SELECT 'job',space_id,'save','write:hash',path,1,modified_at,'grant','completed',path,
    'create',(SELECT id FROM bots WHERE is_main=1),'desktop','run',local_id FROM space_local_entries;
"#;

const BOARD: &str = r#"
INSERT INTO tasks(task_id,source_key,objective_key,origin,created_by,assignee_bot_id,
    execution_conversation_id,goal,coordinator_run_id,status,result)
SELECT 'board','key','coordinate',json_object('channel','desktop','requesterId','local',
    'conversationId','desktop','replyBotId',actor,'sourceMessageId','run'),actor,actor,
    'private','Review','run','done','Done' FROM space_local_jobs;
INSERT INTO task_deliveries(delivery_id,task_id,revision,text,status)
VALUES('answer','board',1,'Done','sending');
"#;

async fn fixture() -> ConversationManager {
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    sqlx::raw_sql(FIXTURE).execute(&pool).await.unwrap();
    ConversationManager::new(Arc::new(pool))
}

async fn count(chat: &ConversationManager) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM messages WHERE id='space-save:job' AND conversation_id='desktop'",
    )
    .fetch_one(chat.pool().as_ref())
    .await
    .unwrap()
}

#[tokio::test]
async fn direct_save_waits_for_turn_and_survives_restart_and_replay() {
    let chat = fixture().await;
    let pool = chat.pool();
    sqlx::query("UPDATE runtime_runs SET state='running'")
        .execute(pool.as_ref())
        .await
        .unwrap();
    publish_ready(&chat).await.unwrap();
    assert_eq!(count(&chat).await, 0);
    sqlx::query("UPDATE runtime_runs SET state='completed'")
        .execute(pool.as_ref())
        .await
        .unwrap();
    publish_ready(&ConversationManager::new(pool.clone()))
        .await
        .unwrap();
    publish_ready(&chat).await.unwrap();
    assert_eq!(count(&chat).await, 1);
    let rich: String =
        sqlx::query_scalar("SELECT rich_content FROM messages WHERE id='space-save:job'")
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
    assert!(rich.contains("A%20%5BB%5D.md"));
    sqlx::query("DELETE FROM messages WHERE id='space-save:job'")
        .execute(pool.as_ref())
        .await
        .unwrap();
    publish_ready(&chat).await.unwrap();
    assert_eq!(count(&chat).await, 0);
}

#[tokio::test]
async fn coordinator_receipt_waits_for_delivery_and_respects_existing_links() {
    for linked in [true, false] {
        let chat = fixture().await;
        let pool = chat.pool();
        sqlx::raw_sql(BOARD).execute(pool.as_ref()).await.unwrap();
        publish_ready(&chat).await.unwrap();
        assert_eq!(count(&chat).await, 0);
        let url = space_file_link(PERSONAL_SPACE_ID, "dir/A [B].md").replace("%2F", "/");
        let msg = delivery_message(
            "answer",
            &format!("[Open]({url}{})", if linked { "" } else { ".bak" }),
        );
        chat.save_message("desktop", &msg).await.unwrap();
        sqlx::query("UPDATE task_deliveries SET status='sent'")
            .execute(pool.as_ref())
            .await
            .unwrap();
        publish_ready(&chat).await.unwrap();
        assert_eq!(count(&chat).await, if linked { 0 } else { 1 });
    }
}

#[tokio::test]
async fn invalidated_receipts_and_foreign_audiences_never_publish() {
    let chat = fixture().await;
    let pool = chat.pool();
    for change in [
        "UPDATE space_local_entries SET modified_at='v2'",
        "UPDATE space_local_entries SET local_id='replacement'",
        "UPDATE space_local_grants SET token_hash='new'",
        "UPDATE space_local_jobs SET actor='other'",
        "UPDATE space_local_jobs SET task_run_id='worker'",
        "UPDATE space_local_jobs SET state='running'",
        "UPDATE conversations SET archived_at='now'",
        "UPDATE conversations SET source='channel'",
        "UPDATE runtime_runs SET abort_requested=1",
        "DELETE FROM messages WHERE id='run'",
    ] {
        let mut tx = pool.begin().await.unwrap();
        sqlx::query(change).execute(&mut *tx).await.unwrap();
        let ready: i64 = sqlx::query_scalar("SELECT count(*) FROM ready_save_links")
            .fetch_one(&mut *tx)
            .await
            .unwrap();
        assert_eq!(ready, 0, "{change}");
        tx.rollback().await.unwrap();
    }
    sqlx::raw_sql(BOARD).execute(pool.as_ref()).await.unwrap();
    sqlx::query("UPDATE tasks SET coordinator_run_id=NULL")
        .execute(pool.as_ref())
        .await
        .unwrap();
    publish_ready(&chat).await.unwrap();
    assert_eq!(count(&chat).await, 0);
}

#[tokio::test]
async fn late_peer_save_mirrors_only_the_original_operator_request() {
    let chat = fixture().await;
    let pool = chat.pool();
    sqlx::raw_sql(
        "INSERT INTO bots(id,slug) VALUES('11111111-1111-4111-8111-111111111111','peer');
         INSERT INTO conversations(id,title,source,created_at,updated_at)
            VALUES('desktop-peer:11111111-1111-4111-8111-111111111111','Peer','desktop_peer','now','now');
         UPDATE messages SET conversation_id='desktop-peer:11111111-1111-4111-8111-111111111111' WHERE id='run';
         UPDATE runtime_runs SET conversation_id='desktop-peer:11111111-1111-4111-8111-111111111111';
         UPDATE space_local_jobs SET actor='11111111-1111-4111-8111-111111111111',conversation='desktop-peer:11111111-1111-4111-8111-111111111111';",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();
    publish_ready(&chat).await.unwrap();
    sqlx::query(
        "INSERT INTO bot_messages(id,from_agent,to_agent,content,created_at,root_chat_conversation_id)
         VALUES('run','operator','11111111-1111-4111-8111-111111111111','Save','now','desktop-peer:11111111-1111-4111-8111-111111111111')",
    ).execute(pool.as_ref()).await.unwrap();
    publish_ready(&chat).await.unwrap();
    publish_ready(&chat).await.unwrap();
    let mirrored: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM bot_messages b JOIN messages m ON m.id=b.id
         WHERE b.reply_to_message_id='run' AND b.from_agent='11111111-1111-4111-8111-111111111111' AND b.to_agent='operator'
         AND b.state='processed' AND m.conversation_id='desktop-peer:11111111-1111-4111-8111-111111111111'
         AND b.rich_content LIKE '%rushdino://space/%'",
    )
    .fetch_one(pool.as_ref())
    .await
    .unwrap();
    assert_eq!(mirrored, 1);
    assert_eq!(count(&chat).await, 0);
}

#[tokio::test]
async fn direct_link_accepts_lowercase_encoding_and_ignores_code() {
    let chat = fixture().await;
    let url = space_file_link(PERSONAL_SPACE_ID, "dir/A [B].md").replace("%2F", "%2f");
    let markdown = format!("[Open]({url})");
    assert!(!links_personal_file(
        &format!("`{markdown}`"),
        "dir/A [B].md"
    ));
    chat.save_message("desktop", &delivery_message("direct-answer", &markdown))
        .await
        .unwrap();
    publish_ready(&chat).await.unwrap();
    assert_eq!(count(&chat).await, 0);
    let handled: bool =
        sqlx::query_scalar("SELECT link_handled FROM space_local_jobs WHERE id='job'")
            .fetch_one(chat.pool().as_ref())
            .await
            .unwrap();
    assert!(handled);
}

#[tokio::test]
async fn failed_publication_rolls_back_only_its_receipt() {
    let chat = fixture().await;
    let pool = chat.pool();
    sqlx::raw_sql(
        "INSERT INTO space_local_entries(space_id,local_id,path,kind,modified_at)
            SELECT space_id,'other','other.md','text','v2' FROM space_local_jobs;
         INSERT INTO space_local_jobs(id,space_id,operation_id,local_id,path,size,modified_at,
            grant_hash,state,result,kind,actor,conversation,origin_run_id,edit_file_id)
            SELECT 'other',space_id,'other','doc','other.md',1,'v2',grant_hash,state,'other.md',
                kind,actor,conversation,origin_run_id,'other' FROM space_local_jobs;
         CREATE TRIGGER fail_first BEFORE INSERT ON messages WHEN NEW.id='space-save:job'
            BEGIN SELECT raise(ABORT,'interrupted'); END;",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();
    publish_ready(&chat).await.unwrap();
    let pending: Vec<String> = sqlx::query_scalar("SELECT id FROM ready_save_links")
        .fetch_all(pool.as_ref())
        .await
        .unwrap();
    assert_eq!(pending, ["job"]);
    sqlx::query("DROP TRIGGER fail_first")
        .execute(pool.as_ref())
        .await
        .unwrap();
    publish_ready(&chat).await.unwrap();
    assert_eq!(count(&chat).await, 1);
}
