use super::*;
use rushdino_security::SecretRedactor;

#[tokio::test]
async fn queued_work_crosses_range_boundary_but_idle_gap_starts_a_new_task() {
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    sqlx::query(
        "INSERT INTO bot_messages (id, from_agent, to_agent, content, created_at)
        VALUES ('m2',(SELECT id FROM bots WHERE is_main=1),'bot','Queued','2026-12-12T00:00:05Z')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO peer_inbox_runs (message_id,run_id) VALUES ('m2','r2')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO runtime_runs
        (id, kind, title, provider, model, trace_id, state, created_at, updated_at, completed_at)
        VALUES ('r2','assistant','Queued','test','model','old-mismatched','completed',
        '2026-12-12T00:00:11Z','2026-12-12T00:00:20Z','2026-12-12T00:00:20Z')",
    )
    .execute(&pool)
    .await
    .unwrap();

    for (id, bot, start, end, cost) in [
        ("t1", "bot", 0, 10, 0),
        ("t2", "bot", 11, 19, 100),
        ("t3", "other", 0, 30, 100),
        ("t4", "bot", 21, 25, 250),
    ] {
        let at = |s| format!("2026-12-12T00:00:{s:02}Z");
        sqlx::query(
            "INSERT INTO trace_spans (span_id,trace_id,agent_id,kind,name,input_excerpt,
                started_at,ended_at,status,attributes_json,created_at)
            VALUES (?1,?1,?2,'request','request',?1,?3,?4,'ok',?5,?3)",
        )
        .bind(id)
        .bind(bot)
        .bind(at(start))
        .bind(at(end))
        .bind((id == "t2").then_some(r#"{"messageId":"m2"}"#))
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO trace_spans (span_id,trace_id,agent_id,kind,name,started_at,
                created_at,status,prompt_tokens,completion_tokens,cost_micro_usd,provider,model)
            VALUES (?1 || '-call',?1,?2,'llm_call','llm_call',?3,?3,'ok',10,4,?4,'unknown','unknown')")
            .bind(id).bind(bot).bind(at(start)).bind(cost)
            .execute(&pool).await.unwrap();
    }

    let tasks = recent(
        &pool,
        "2026-12-12T00:00:12Z",
        "bot",
        &SecretRedactor::new(vec![]),
    )
    .await
    .unwrap();
    assert_eq!(tasks.len(), 2);
    assert_eq!(tasks[0].title, "t4");
    assert_eq!(tasks[0].cost_usd, Some(0.00025));
    assert_eq!(tasks[1].duration_ms, Some(20_000));
    assert_eq!(tasks[1].total_tokens, Some(28));
    assert_eq!(tasks[1].cost_usd, None);
    assert_eq!(tasks[1].traces.len(), 2);
    assert_eq!(tasks[1].traces[1].trace_id, "t2");
    assert_eq!(tasks[1].status, "completed");
}

async fn channel_fixture() -> sqlx::SqlitePool {
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    sqlx::raw_sql(
        "INSERT INTO bots(id,slug) VALUES ('00000000-0000-4000-8000-000000000011','peer');
         INSERT INTO conversations(id,title,source,created_at,updated_at)
            VALUES ('channel-sales','Sales','channel','now','now');
         INSERT INTO channels(id,platform,external_chat_id,kind,title,conversation_id)
            VALUES ('sales','telegram','-1','group','Team fixture-secret','channel-sales');
         INSERT INTO channel_messages(id,channel_id,direction,platform_message_id,bot_id,text,state)
            VALUES ('in1','sales','in','101',(SELECT id FROM bots WHERE is_main=1),'Review   fixture-secret  please','routed'),
                   ('in2','sales','in','102','00000000-0000-4000-8000-000000000011','Second message','routed');
         INSERT INTO channel_message_turns(inbound_id,bot_id,agent_message_id)
            VALUES ('in1',(SELECT id FROM bots WHERE is_main=1),'main1'),('in1','00000000-0000-4000-8000-000000000011','peer1'),('in2','00000000-0000-4000-8000-000000000011','peer2');
         INSERT INTO runtime_runs(id,kind,title,provider,model,trace_id,conversation_id,state,created_at,updated_at)
            VALUES ('r','assistant','test','test','m','main-trace','channel-sales','completed','2026-12-12T00:00:01Z','now');
         INSERT INTO channel_turn_runs(run_id,inbound_id) VALUES ('r','in1');
         INSERT INTO user_notifications(id,conversation_id,run_id,kind,text,created_at)
            VALUES ('n','channel-sales','r','progress','Here it is','now');
         INSERT INTO channel_messages(id,channel_id,direction,platform_message_id,bot_id,text,state,source_ref)
            VALUES ('out1','sales','out','103',(SELECT id FROM bots WHERE is_main=1),'Here it is','sent','notification:n');
         INSERT INTO trace_spans(span_id,trace_id,agent_id,conversation_id,kind,name,input_excerpt,output_excerpt,
                                 attributes_json,started_at,ended_at,status,created_at)
            VALUES ('s','main-trace',(SELECT id FROM bots WHERE is_main=1),'channel-sales','request','request',
                    '[Started by agent channel:sales, not the user] Internal instructions','[NO_REPLY]',
                    NULL,'2026-12-12T00:00:01Z','2026-12-12T00:00:04Z','ok','now'),
                   ('p1','p1','00000000-0000-4000-8000-000000000011','inbox-00000000-0000-4000-8000-000000000011@channel-sales','request','request','first','[NO_REPLY]',
                    json_object('messageId','peer1'),'2026-12-12T00:00:01Z','2026-12-12T00:00:04Z','ok','now'),
                   ('p2','p2','00000000-0000-4000-8000-000000000011','inbox-00000000-0000-4000-8000-000000000011@channel-sales','request','request','second','[NO_REPLY]',
                    json_object('messageId','peer2'),'2026-12-12T00:00:03Z','2026-12-12T00:00:05Z','ok','now'),
                   ('react','p1','00000000-0000-4000-8000-000000000011','inbox-00000000-0000-4000-8000-000000000011@channel-sales','tool_call','channel_send',NULL,json_object('reacted',true,'emoji','👍'),
                    NULL,'2026-12-12T00:00:02Z','2026-12-12T00:00:03Z','ok','now');",
    ).execute(&pool).await.unwrap();
    pool
}

async fn channel_task(pool: &sqlx::SqlitePool, bot: &str) -> serde_json::Value {
    let redactor = SecretRedactor::new(vec!["fixture-secret".into()]);
    let main_id = rushdino_common::bot_identity::main_id(pool).await.unwrap();
    let bot = if bot == "main" { main_id.as_str() } else { bot };
    let tasks = recent(pool, "", bot, &redactor).await.unwrap();
    assert_eq!(tasks.len(), 1);
    let value = serde_json::json!(tasks[0]);
    for private in [
        "Started by agent",
        "Internal instructions",
        "fixture-secret",
        "channel-sales",
        "main1",
    ] {
        assert!(!value.to_string().contains(private));
    }
    value
}

#[tokio::test]
async fn channel_task_uses_the_trigger_and_confirmed_public_delivery() {
    let pool = channel_fixture().await;
    let task = channel_task(&pool, "main").await;
    assert_eq!(task["title"], "Review [REDACTED:credential] please");
    assert_eq!(task["traces"][0]["title"], task["title"]);
    assert_eq!(
        task["channel"],
        serde_json::json!({
            "platform":"telegram","title":"Team [REDACTED:credential]","outcome":"replied"
        })
    );
    assert_eq!(task["traces"][0]["channel"], task["channel"]);

    // A completed request, a skipped duplicate or a pending post is not a delivery.
    sqlx::query("UPDATE trace_spans SET output_excerpt = 'Generated reply' WHERE span_id = 's'")
        .execute(&pool)
        .await
        .unwrap();
    for (state, expected) in [
        ("pending", None),
        ("skipped", None),
        ("failed", Some("delivery_failed")),
    ] {
        sqlx::query(
            "UPDATE channel_messages SET state = ?1, platform_message_id = NULL WHERE id='out1'",
        )
        .bind(state)
        .execute(&pool)
        .await
        .unwrap();
        let task = channel_task(&pool, "main").await;
        assert_eq!(task["status"], "completed");
        assert_eq!(task["channel"]["outcome"].as_str(), expected);
    }
    sqlx::query("DELETE FROM channel_turn_runs")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        channel_task(&pool, "main").await["title"],
        "Channel message"
    );
}

#[tokio::test]
async fn shared_channel_keeps_actions_per_bot_and_per_request() {
    let pool = channel_fixture().await;
    let task = channel_task(&pool, "00000000-0000-4000-8000-000000000011").await;
    assert_eq!(task["traces"][0]["channel"]["outcome"], "reacted");
    assert_eq!(task["traces"][1]["title"], "Second message");
    assert_eq!(task["traces"][1]["channel"]["outcome"], "no_reply");
    assert_eq!(task["channel"]["platform"], "telegram");
    assert!(task["channel"]["outcome"].is_null());

    sqlx::raw_sql(
        "INSERT INTO bot_messages(id,from_agent,to_agent,content,reply_to_message_id,created_at)
            VALUES ('answer','00000000-0000-4000-8000-000000000011','channel:sales','Here','peer1','now');
         INSERT INTO channel_messages(id,channel_id,direction,platform_message_id,bot_id,text,state,source_ref)
            VALUES ('out2','sales','out','104','00000000-0000-4000-8000-000000000011','Here','sent','agent_message:answer');
         UPDATE trace_spans SET input_excerpt = NULL WHERE span_id='p2';",
    ).execute(&pool).await.unwrap();
    let task = channel_task(&pool, "00000000-0000-4000-8000-000000000011").await;
    assert_eq!(
        task["traces"][0]["channel"]["outcome"],
        "replied_and_reacted"
    );
    assert_eq!(task["traces"][1]["title"], "Bot work");
    assert_eq!(task["traces"][1]["channel"]["outcome"], "no_reply");

    sqlx::query("UPDATE trace_spans SET conversation_id = 'desktop' WHERE span_id='p2'")
        .execute(&pool)
        .await
        .unwrap();
    let task = channel_task(&pool, "00000000-0000-4000-8000-000000000011").await;
    assert!(task.get("channel").is_none());
    assert!(task["traces"][1].get("channel").is_none());
}

#[tokio::test]
async fn channel_send_distinguishes_queued_posts_from_confirmed_sends_and_edits() {
    let pool = channel_fixture().await;
    sqlx::raw_sql(
        "INSERT INTO trace_spans(span_id,trace_id,agent_id,kind,name,status,output_excerpt,started_at,created_at)
            VALUES ('send','p2','00000000-0000-4000-8000-000000000011','tool_call','channel_send','ok',
                    json_object('queued',1,'channel_id','sales','message_id','tx'),'now','now');
         INSERT INTO channel_messages(id,channel_id,direction,bot_id,text,state,source_ref)
            VALUES ('tx','sales','out','00000000-0000-4000-8000-000000000011','Message','pending','tool:tx');",
    ).execute(&pool).await.unwrap();
    assert!(
        channel_task(&pool, "00000000-0000-4000-8000-000000000011").await["traces"][1]["channel"]
            ["outcome"]
            .is_null()
    );
    sqlx::query("UPDATE channel_messages SET state='sent',platform_message_id='105' WHERE id='tx'")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        channel_task(&pool, "00000000-0000-4000-8000-000000000011").await["traces"][1]["channel"]
            ["outcome"],
        "replied"
    );
    sqlx::query("UPDATE trace_spans SET output_excerpt = 'truncated' WHERE span_id='send'")
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        channel_task(&pool, "00000000-0000-4000-8000-000000000011").await["traces"][1]["channel"]
            ["outcome"]
            .is_null()
    );
    for (channel, edited, expected) in [
        ("sales", false, "replied"),
        ("other", false, "no_reply"),
        ("sales", true, "no_reply"),
    ] {
        sqlx::query("UPDATE trace_spans SET output_excerpt=?1 WHERE span_id='send'")
            .bind(serde_json::json!({"sent":true,"channel_id":channel,"message_id":"106","edited":edited}).to_string())
            .execute(&pool).await.unwrap();
        assert_eq!(
            channel_task(&pool, "00000000-0000-4000-8000-000000000011").await["traces"][1]
                ["channel"]["outcome"],
            expected
        );
    }
}

#[tokio::test]
async fn recovered_channel_request_and_calls_match_the_usage_table() {
    let pool = channel_fixture().await;
    sqlx::raw_sql(
        "UPDATE trace_spans SET agent_id=NULL WHERE span_id='s';
         INSERT INTO trace_spans(span_id,trace_id,parent_span_id,kind,name,status,prompt_tokens,
            completion_tokens,cost_micro_usd,started_at,created_at)
            VALUES ('model','main-trace','s','llm_call','llm_call','ok',90,10,250,'2026-12-12T00:00:02Z','now');"
    ).execute(&pool).await.unwrap();
    let task = channel_task(&pool, "main").await;
    let rows = rushdino_agent::tracing::usage::bots(&pool, "2026-12-11T00:00:00Z")
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0].agent_id,
        rushdino_common::bot_identity::main_id(&pool).await.unwrap()
    );
    assert_eq!(rows[0].total_tokens, 100);
    assert_eq!(task["totalTokens"], rows[0].total_tokens);
    assert_eq!(task["costUsd"], 0.00025);
    assert_eq!(task["channel"]["outcome"], "replied");
    assert_eq!(task["title"], "Review [REDACTED:credential] please");
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM trace_spans WHERE trace_id='main-trace' AND agent_id IS NOT NULL"
        )
        .fetch_one(&pool)
        .await
        .unwrap(),
        0
    );
}
