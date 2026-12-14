use super::*;

#[tokio::test]
async fn collects_only_owned_finished_work_and_refreshes_late_corrections() {
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    let main = rushdino_common::bot_identity::main_id(&pool).await.unwrap();
    let start = (Utc::now() - chrono::Duration::minutes(3)).to_rfc3339();
    let end = (Utc::now() - chrono::Duration::minutes(2)).to_rfc3339();
    sqlx::query("INSERT INTO messages(id,conversation_id,role,content,created_at) VALUES('u','desktop','user','request',?1),('reply','desktop','assistant','reply',?2),('u2','desktop','user','correction',?2)")
        .bind(&start).bind(&end).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO trace_spans(span_id,trace_id,kind,name,status,conversation_id,agent_id,started_at,ended_at,created_at) VALUES('t','t','request','request','ok','desktop',(SELECT id FROM bots WHERE is_main=1),?1,?2,?1),('foreign','foreign','request','request','ok','desktop','other',?1,?2,?1)")
        .bind(&start).bind(&end).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO trace_message_links(message_id,trace_id,conversation_id,created_at) VALUES('reply','t','desktop',?1),('u','t','desktop',?1)")
        .bind(&end).execute(&pool).await.unwrap();
    for id in ["a", "b"] {
        sqlx::query("INSERT INTO trace_spans(span_id,trace_id,kind,name,status,agent_id,input_excerpt,started_at,created_at) VALUES(?1,'t','tool_call','read','ok',(SELECT id FROM bots WHERE is_main=1),'same',?2,?2)")
            .bind(id).bind(&start).execute(&pool).await.unwrap();
    }
    collect(&pool).await.unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM dream_tasks")
            .fetch_one(&pool)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT feedback FROM dream_tasks WHERE task_id='t'")
            .fetch_one(&pool)
            .await
            .unwrap(),
        "unknown"
    );
    assert_eq!(sqlx::query_scalar::<_, i64>("SELECT occurrences FROM dream_task_signals WHERE task_id='t' AND detector='repeated_read'").fetch_one(&pool).await.unwrap(), 2);
    sqlx::query("INSERT INTO observations(id,source_id,provenance,kind,content,evidence_json,created_at) VALUES('o','source','user','correction','correct',json_object('conversationId','desktop','messageId','reply','userMessageId','u2','agentId',(SELECT id FROM bots WHERE is_main=1)),?1)")
        .bind(&end).execute(&pool).await.unwrap();
    collect(&pool).await.unwrap();
    collect(&pool).await.unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT feedback FROM dream_tasks WHERE task_id='t'")
            .fetch_one(&pool)
            .await
            .unwrap(),
        "correction"
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM dream_task_signals WHERE task_id='t' AND detector='correction'"
        )
        .fetch_one(&pool)
        .await
        .unwrap(),
        1
    );
    let tasks = recent(&pool, &start, &main, &SecretRedactor::new(vec![]))
        .await
        .unwrap();
    assert_eq!(tasks[0].feedback, "correction");
    assert!(tasks[0].signals.iter().any(|s| s == "correction"));
    sqlx::query("INSERT INTO dream_task_signals(task_id,detector,signature,occurrences) VALUES('t','exploration','sample',1)")
        .execute(&pool).await.unwrap();
    collect(&pool).await.unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM dream_task_signals WHERE detector='exploration'"
        )
        .fetch_one(&pool)
        .await
        .unwrap(),
        1
    );
    assert!(!recent(&pool, &start, &main, &SecretRedactor::new(vec![]))
        .await
        .unwrap()[0]
        .signals
        .iter()
        .any(|s| s == "exploration"));
    sqlx::query("INSERT INTO private_instruction_sources(message_id) VALUES('u')")
        .execute(&pool)
        .await
        .unwrap();
    collect(&pool).await.unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM dream_tasks")
            .fetch_one(&pool)
            .await
            .unwrap(),
        0
    );
}

#[tokio::test]
async fn outliers_compare_only_prior_work_by_same_bot_and_model() {
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    let start = (Utc::now() - chrono::Duration::minutes(2)).to_rfc3339();
    let end = (Utc::now() - chrono::Duration::minutes(1)).to_rfc3339();
    sqlx::query("INSERT INTO messages(id,conversation_id,role,content,created_at) VALUES('u','desktop','user','request',?1)").bind(&start).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO trace_spans(span_id,trace_id,kind,name,status,conversation_id,agent_id,started_at,ended_at,created_at) VALUES('t','t','request','request','ok','desktop',(SELECT id FROM bots WHERE is_main=1),?1,?2,?1)")
        .bind(&start).bind(&end).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO trace_message_links(message_id,trace_id,conversation_id,created_at) VALUES('u','t','desktop',?1)").bind(&start).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO trace_spans(span_id,trace_id,kind,name,status,agent_id,started_at,created_at,model) VALUES('llm','t','llm_call','llm','ok',(SELECT id FROM bots WHERE is_main=1),?1,?1,'m'),('tool','t','tool_call','read','ok',(SELECT id FROM bots WHERE is_main=1),?1,?1,NULL)")
        .bind(&start).execute(&pool).await.unwrap();
    let tool = rushdino_common::digest::sha256_hex(b"read");
    let cohort = rushdino_common::digest::sha256_hex(tool.as_bytes());
    for i in 0..5 {
        sqlx::query("INSERT INTO dream_tasks(task_id,agent_id,started_at,ended_at,status,duration_ms,model,cohort,trace_ids) VALUES(?1,'other','2000-01-01T00:00:00Z','2000-01-01T00:00:01Z','completed',1000,'m',?2,'[]')")
            .bind(format!("foreign{i}")).bind(&cohort).execute(&pool).await.unwrap();
    }
    collect(&pool).await.unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM dream_task_signals WHERE task_id='t' AND detector='time_outlier'"
        )
        .fetch_one(&pool)
        .await
        .unwrap(),
        0
    );
    for i in 0..5 {
        sqlx::query("INSERT INTO dream_tasks(task_id,agent_id,started_at,ended_at,status,duration_ms,model,cohort,trace_ids) VALUES(?1,(SELECT id FROM bots WHERE is_main=1),'2000-01-01T00:00:00Z','2000-01-01T00:00:01Z','completed',1000,'m',?2,'[]')")
            .bind(format!("peer{i}")).bind(&cohort).execute(&pool).await.unwrap();
    }
    collect(&pool).await.unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM dream_task_signals WHERE task_id='t' AND detector='time_outlier'"
        )
        .fetch_one(&pool)
        .await
        .unwrap(),
        1
    );
    sqlx::query("DELETE FROM trace_spans WHERE span_id='tool'")
        .execute(&pool)
        .await
        .unwrap();
    collect(&pool).await.unwrap();
    let profile = || {
        sqlx::query_as::<_, (String, String)>(
            "SELECT model,cohort FROM dream_tasks WHERE task_id='t'",
        )
        .fetch_one(&pool)
    };
    let (model, chat) = profile().await.unwrap();
    assert_eq!(model, "m");
    assert!(!chat.is_empty() && chat != cohort);
    sqlx::query("INSERT INTO trace_spans(span_id,trace_id,kind,name,status,agent_id,started_at,created_at,model)
        VALUES('other-model','t','llm_call','llm','ok',(SELECT id FROM bots WHERE is_main=1),?1,?1,'second')")
        .bind(&start).execute(&pool).await.unwrap();
    collect(&pool).await.unwrap();
    assert!(profile().await.unwrap().0.is_empty());
}

#[tokio::test]
async fn merging_intervals_removes_the_obsolete_task() {
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    let base = Utc::now() - chrono::Duration::minutes(2);
    for (id, start, end) in [("a", 0, 10), ("b", 20, 30)] {
        let from = (base + chrono::Duration::seconds(start)).to_rfc3339();
        let to = (base + chrono::Duration::seconds(end)).to_rfc3339();
        sqlx::query("INSERT INTO messages(id,conversation_id,role,content,created_at) VALUES(?1,'desktop','user','request',?2)").bind(id).bind(&from).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO trace_spans(span_id,trace_id,kind,name,status,conversation_id,agent_id,started_at,ended_at,created_at) VALUES(?1,?1,'request','request','ok','desktop',(SELECT id FROM bots WHERE is_main=1),?2,?3,?2)").bind(id).bind(&from).bind(&to).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO trace_message_links(message_id,trace_id,conversation_id,created_at) VALUES(?1,?1,'desktop',?2)").bind(id).bind(&from).execute(&pool).await.unwrap();
    }
    collect(&pool).await.unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM dream_tasks")
            .fetch_one(&pool)
            .await
            .unwrap(),
        2
    );
    let from = (base + chrono::Duration::seconds(5)).to_rfc3339();
    let to = (base + chrono::Duration::seconds(25)).to_rfc3339();
    sqlx::query("INSERT INTO messages(id,conversation_id,role,content,created_at) VALUES('bridge','desktop','user','request',?1)").bind(&from).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO trace_spans(span_id,trace_id,kind,name,status,conversation_id,agent_id,started_at,ended_at,created_at) VALUES('bridge','bridge','request','request','ok','desktop',(SELECT id FROM bots WHERE is_main=1),?1,?2,?1)").bind(&from).bind(&to).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO trace_message_links(message_id,trace_id,conversation_id,created_at) VALUES('bridge','bridge','desktop',?1)").bind(&from).execute(&pool).await.unwrap();
    collect(&pool).await.unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM dream_tasks")
            .fetch_one(&pool)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT json_array_length(trace_ids) FROM dream_tasks")
            .fetch_one(&pool)
            .await
            .unwrap(),
        3
    );
}

#[tokio::test]
async fn inbox_receipt_must_match_the_bot_lane_and_exclude_external_sources() {
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    let at = Utc::now().to_rfc3339();
    sqlx::query(
        "INSERT INTO conversations(id,title,kind,source,created_at,updated_at) VALUES
      ('inbox-writer','Writer','agent','agent',?1,?1)",
    )
    .bind(&at)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO agent_messages(id,from_agent,to_agent,content,created_at,queue_key,kind)
      VALUES('q','operator','writer','Summarize the report',?1,'writer','request')",
    )
    .bind(&at)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO messages(id,conversation_id,role,content,created_at)
      VALUES('inbox-user:q','inbox-writer','user','request',?1)",
    )
    .bind(&at)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO trace_message_links(message_id,trace_id,conversation_id,created_at)
      VALUES('inbox-user:q','trace','inbox-writer',?1)",
    )
    .bind(&at)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO trace_spans(span_id,trace_id,kind,name,status,conversation_id,agent_id,started_at,ended_at,created_at,attributes_json)
      VALUES('root','trace','request','request','ok','inbox-writer','writer',?1,?1,?1,json_object('messageId','q')),
            ('search','trace','tool_call','tool_search','ok','inbox-writer','writer',?1,?1,?1,json_object('discoveryOutcome','miss'))")
      .bind(&at).execute(&pool).await.unwrap();
    super::super::collect_task_signals(&pool).await.unwrap();
    let result =
        sqlx::query_as::<_, (String, String)>("SELECT agent_id,detector FROM dream_issues")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(result, ("writer".to_string(), "discovery_miss".to_string()));
    sqlx::query("UPDATE agent_messages SET queue_key='other' WHERE id='q'")
        .execute(&pool)
        .await
        .unwrap();
    assert!(!inbox_owner(&pool, "trace", "inbox-writer", "writer")
        .await
        .unwrap());
    sqlx::query("UPDATE agent_messages SET queue_key='writer',outside_sources_json=json_array('channel:abc') WHERE id='q'").execute(&pool).await.unwrap();
    assert!(!inbox_owner(&pool, "trace", "inbox-writer", "writer")
        .await
        .unwrap());
    sqlx::query("UPDATE agent_messages SET outside_sources_json=NULL WHERE id='q'")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO private_instruction_sources(message_id) VALUES ('q')")
        .execute(&pool)
        .await
        .unwrap();
    collect(&pool).await.unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM dream_tasks")
            .fetch_one(&pool)
            .await
            .unwrap(),
        0
    );
}

#[tokio::test]
async fn backfill_goes_beyond_visible_tasks_and_rechecks_when_the_runtime_settles() {
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    let main = rushdino_common::bot_identity::main_id(&pool).await.unwrap();
    let at = Utc::now() - chrono::Duration::days(2);
    for i in 0..52 {
        let id = format!("t{i}");
        let start = (at + chrono::Duration::minutes(i)).to_rfc3339();
        sqlx::query("INSERT INTO messages(id,conversation_id,role,content,created_at) VALUES(?1,'desktop','user','task',?2)").bind(&id).bind(&start).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO trace_message_links(message_id,trace_id,conversation_id,created_at) VALUES(?1,?1,'desktop',?2)").bind(&id).bind(&start).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO trace_spans(span_id,trace_id,kind,name,status,conversation_id,agent_id,started_at,ended_at,created_at) VALUES(?1,?1,'request','request','ok','desktop',(SELECT id FROM bots WHERE is_main=1),?2,?2,?2)").bind(&id).bind(&start).execute(&pool).await.unwrap();
    }
    let last = (at + chrono::Duration::minutes(51)).to_rfc3339();
    sqlx::query("INSERT INTO runtime_runs(id,kind,title,provider,model,trace_id,state,created_at,updated_at)
       VALUES('r','assistant','work','test','m','t51','running',?1,?1)").bind(&last).execute(&pool).await.unwrap();
    super::super::collect_task_signals(&pool).await.unwrap();
    let count =
        || sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM dream_tasks").fetch_one(&pool);
    assert_eq!(count().await.unwrap(), 51);
    assert_eq!(
        recent(&pool, "", &main, &SecretRedactor::new(vec![]))
            .await
            .unwrap()
            .len(),
        50
    );
    sqlx::query("UPDATE runtime_runs SET state='completed',completed_at=?1 WHERE id='r'")
        .bind(&last)
        .execute(&pool)
        .await
        .unwrap();
    super::super::collect_task_signals(&pool).await.unwrap();
    assert_eq!(count().await.unwrap(), 52);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM dream_task_refresh")
            .fetch_one(&pool)
            .await
            .unwrap(),
        0
    );
}

#[tokio::test]
async fn late_message_link_recovers_only_retries_with_the_same_target() {
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    let at = (Utc::now() - chrono::Duration::minutes(2)).to_rfc3339();
    sqlx::query("INSERT INTO trace_spans(span_id,trace_id,kind,name,status,conversation_id,agent_id,started_at,ended_at,created_at)
        VALUES('root','t','request','request','ok','desktop',(SELECT id FROM bots WHERE is_main=1),?1,?1,?1)")
        .bind(&at).execute(&pool).await.unwrap();
    super::super::collect_task_signals(&pool).await.unwrap();
    let total =
        || sqlx::query_scalar::<_, i64>("SELECT count(*) FROM dream_tasks").fetch_one(&pool);
    assert_eq!(total().await.unwrap(), 0);
    sqlx::query("INSERT INTO messages(id,conversation_id,role,content,created_at) VALUES('u','desktop','user','request',?1)")
        .bind(&at).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO trace_spans(span_id,trace_id,kind,name,status,agent_id,input_excerpt,started_at,created_at)
        VALUES ('a','t','tool_call','read','error',(SELECT id FROM bots WHERE is_main=1),'a',?1,?1),
               ('b','t','tool_call','read','error',(SELECT id FROM bots WHERE is_main=1),'b',?1,?1),
               ('c','t','tool_call','read','ok',(SELECT id FROM bots WHERE is_main=1),'b',?1,?1)")
        .bind(&at).execute(&pool).await.unwrap();
    sqlx::query(
        "INSERT INTO trace_message_links(message_id,trace_id,conversation_id,created_at)
        VALUES('u','t','desktop',?1)",
    )
    .bind(&at)
    .execute(&pool)
    .await
    .unwrap();
    super::super::collect_task_signals(&pool).await.unwrap();
    assert_eq!(total().await.unwrap(), 1);
    let signals: Vec<(String, i64)> = sqlx::query_as(
        "SELECT detector,occurrences FROM dream_task_signals
        WHERE task_id='t' AND detector LIKE 'tool_%' ORDER BY detector",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        signals,
        [
            ("tool_failure".to_owned(), 1),
            ("tool_recovery".to_owned(), 1)
        ]
    );
}
