use super::*;

#[tokio::test]
async fn queued_work_crosses_range_boundary_but_idle_gap_starts_a_new_task() {
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    sqlx::query(
        "INSERT INTO agent_messages (id, from_agent, to_agent, content, created_at)
        VALUES ('m2','main','bot','Queued','2026-12-12T00:00:05Z')",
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

    let tasks = recent(&pool, "2026-12-12T00:00:12Z", "bot").await.unwrap();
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
