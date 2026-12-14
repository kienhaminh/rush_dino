use super::*;
const OLD: &str =
    "---\nname: edit\ndescription: Edit a file.\n---\nRead the file when context is missing.\n";
const NEW:&str="---\nname: edit\ndescription: Edit a file.\n---\nRead the file when context is missing or changed.\n";

async fn task(pool: &SqlitePool, n: i64, after: bool) {
    let id = format!("task-{after}-{n}");
    let date = if after { "2099-01-01" } else { "2001-01-01" };
    let feedback = if after { "correction" } else { "follow_up" };
    let version = if after { NEW } else { OLD };
    sqlx::query("INSERT INTO dream_tasks(task_id,agent_id,started_at,ended_at,status,total_tokens,cost_micro_usd,model,cohort,trace_ids,feedback,observation_ids)
       VALUES(?1,(SELECT id FROM bots WHERE is_main=1),?2,?2,'completed',100,10,'model','editing',json_array(?1),?3,json_array(?4))")
        .bind(&id).bind(date).bind(feedback).bind(format!("o{n}")).execute(pool).await.unwrap();
    sqlx::query("INSERT INTO dream_exposures VALUES(?1,(SELECT id FROM bots WHERE is_main=1),'skill','edit',?2)")
        .bind(&id)
        .bind(sha256_hex(version.as_bytes()))
        .execute(pool)
        .await
        .unwrap();
}

async fn setup() -> (tempfile::TempDir, SqlitePool) {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join("skills/edit");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("SKILL.md"), OLD).unwrap();
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    sqlx::query("INSERT INTO dream_runs(id,trigger,status,started_at) VALUES('d','schedule','running','now')").execute(&pool).await.unwrap();
    let evidence = vec![
        "Read the changed file again".to_owned(),
        "Refresh the stale file".to_owned(),
    ];
    for (n, content) in evidence.iter().enumerate() {
        sqlx::query("INSERT INTO observations(id,source_id,provenance,kind,content,created_at) VALUES(?1,?1,'user','correction',?2,'now')")
            .bind(format!("o{n}")).bind(content).execute(&pool).await.unwrap();
    }
    for i in 0..5 {
        task(&pool, i, false).await;
    }
    sqlx::query("INSERT INTO dream_proposals(id,dream_id,kind,subject,before_text,after_text,diff,evidence_json,created_at,automatic) VALUES('p','d','skill','edit',?1,?2,'diff','[\"o0\",\"o1\"]','now',1)")
        .bind(OLD).bind(NEW).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO dream_skill_proposals(id,dream_id,skill,base_hash,candidate,diff,rationale,evidence_json,through_sequence,status,created_at)
      VALUES('p','d','edit',?1,?2,'diff','use current content','[\"o0\",\"o1\"]',2,'proposed','now')")
        .bind(sha256_hex(OLD.as_bytes())).bind(NEW).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO dream_calibration_checks(route_key,checked_at,status,details) VALUES('model',?1,'passed','{}')")
        .bind(Utc::now().to_rfc3339()).execute(&pool).await.unwrap();
    let mut conn = pool.acquire().await.unwrap();
    event(&mut conn, "p", "d", "proposed", "new draft", &json!({}))
        .await
        .unwrap();
    assert!(!eligible(&mut conn, "p").await.unwrap());
    let checks = json!({"route":"model","sourceHash":fingerprint(&evidence),
        "baseHash":sha256_hex(OLD.as_bytes()),"candidateHash":sha256_hex(NEW.as_bytes()),"verdict":"pass",
        "scores":{"faithful":1.0,"portable":1.0},"suite":"document-freshness-v1",
        "cases":(["missing_context","changed_file","current_context"].map(|id|json!({"id":id,"baseline":{"status":if id=="changed_file"{"fail"}else{"pass"}},"candidate":{"status":"pass"}})))});
    event(
        &mut conn,
        "p",
        "d",
        "verified",
        "paired checks passed",
        &checks,
    )
    .await
    .unwrap();
    assert!(eligible(&mut conn, "p").await.unwrap());
    drop(conn);
    (home, pool)
}

#[tokio::test]
async fn automatic_activation_measures_exact_revisions_and_restores_on_regression() {
    let (home, pool) = setup().await;
    let file = home.path().join("skills/edit/SKILL.md");
    versions::activate_automatic(&pool, home.path(), "p")
        .await
        .unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), NEW);
    for n in 0..4 {
        task(&pool, n, true).await;
    }
    monitor(&pool, home.path(), "d").await.unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), NEW);
    task(&pool, 4, true).await;
    monitor(&pool, home.path(), "d").await.unwrap();
    monitor(&pool, home.path(), "d").await.unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), OLD);
    let events: Vec<String> = sqlx::query_scalar(
        "SELECT status FROM dream_proposal_events WHERE proposal_id='p' ORDER BY id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        events,
        [
            "proposed",
            "verified",
            "applied",
            "measuring",
            "regressed",
            "rolled_back"
        ]
    );
    let snapshot: (String, String) =
        sqlx::query_as("SELECT before_text,after_text FROM dream_proposals WHERE id='p'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(snapshot, (OLD.into(), NEW.into()));
}

#[tokio::test]
async fn exact_correction_rate_thresholds_confirm_then_revert() {
    let (home, pool) = setup().await;
    versions::activate_automatic(&pool, home.path(), "p")
        .await
        .unwrap();
    for n in 5..10 {
        task(&pool, n, false).await;
    }
    for n in 0..10 {
        task(&pool, n, true).await;
    }
    // 60% to 40% is precisely a 20 point improvement.
    sqlx::query(
        "UPDATE dream_tasks SET feedback=CASE
        WHEN task_id BETWEEN 'task-false-0' AND 'task-false-5'
          OR task_id BETWEEN 'task-true-0' AND 'task-true-3' THEN 'correction'
        ELSE 'follow_up' END",
    )
    .execute(&pool)
    .await
    .unwrap();
    monitor(&pool, home.path(), "d").await.unwrap();
    let latest =
        "SELECT status FROM dream_proposal_events WHERE proposal_id='p' ORDER BY id DESC LIMIT 1";
    assert_eq!(
        sqlx::query_scalar::<_, String>(latest)
            .fetch_one(&pool)
            .await
            .unwrap(),
        "confirmed"
    );

    // Reclassified feedback brings the samples to 40% and 70%.
    sqlx::query(
        "UPDATE dream_tasks SET feedback=CASE
        WHEN task_id BETWEEN 'task-false-0' AND 'task-false-3'
          OR task_id BETWEEN 'task-true-0' AND 'task-true-6' THEN 'correction'
        ELSE 'follow_up' END",
    )
    .execute(&pool)
    .await
    .unwrap();
    monitor(&pool, home.path(), "d").await.unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, String>(latest)
            .fetch_one(&pool)
            .await
            .unwrap(),
        "rolled_back"
    );
}

#[tokio::test]
async fn recovery_rechecks_provenance_and_preserves_installed_skill() {
    let (home, pool) = setup().await;
    sqlx::query("INSERT INTO dream_skill_versions(proposal_id,skill,before_content,after_content,before_hash,after_hash,state,created_at,updated_at,automatic)
      VALUES('p','edit',?1,?2,?3,?4,'activating','now','now',1)")
        .bind(OLD.as_bytes()).bind(NEW.as_bytes()).bind(sha256_hex(OLD.as_bytes())).bind(sha256_hex(NEW.as_bytes())).execute(&pool).await.unwrap();
    sqlx::query("DELETE FROM dream_exposures WHERE trace_id='task-false-1'")
        .execute(&pool)
        .await
        .unwrap();
    assert!(versions::recover(&pool, home.path()).await.is_err());
    assert_eq!(
        std::fs::read_to_string(home.path().join("skills/edit/SKILL.md")).unwrap(),
        OLD
    );
    let journals: i64 = sqlx::query_scalar("SELECT count(*) FROM dream_skill_versions")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(journals, 0);
}

#[tokio::test]
async fn proposal_usage_survives_trace_retention_without_duplicating_spans() {
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    sqlx::query("INSERT INTO trace_spans(span_id,trace_id,kind,name,status,started_at,created_at,prompt_tokens,completion_tokens,cost_micro_usd,attributes_json)
      VALUES('span','trace','llm_call','chat','ok','now','now',13,5,21,json_object('dreamProposal','p','dreamStage','skill_candidate'))")
        .execute(&pool).await.unwrap();
    sqlx::query("DELETE FROM trace_spans WHERE trace_id='trace'")
        .execute(&pool)
        .await
        .unwrap();
    let usage:(i64,i64,i64)=sqlx::query_as("SELECT count(*),sum(tokens),sum(cost_micro_usd) FROM dream_proposal_usage WHERE proposal_id='p'").fetch_one(&pool).await.unwrap();
    assert_eq!(usage, (1, 18, 21));
}
