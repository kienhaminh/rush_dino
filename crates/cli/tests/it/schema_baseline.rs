//! Fresh creation, reopen, pre-baseline backup and newer-schema refusal through
//! the recovery CLI. Evidence is written to `$CARGO_TARGET_TMPDIR/schema_baseline.json`.
//!
//! Failure modes: missing final columns or constraints, duplicate startup seeds,
//! reset on reopen or partial migration, lost legacy backup, or reset when the schema is too new.
use std::path::Path;

use rushdino_common::db;
use serde_json::json;

use super::support::{cli, write_home};

fn backups(home: &Path) -> Vec<std::path::PathBuf> {
    std::fs::read_dir(home)
        .expect("read home")
        .map(|entry| entry.expect("entry").path())
        .filter(|path| path.to_string_lossy().contains(".pre-baseline-"))
        .collect()
}

#[tokio::test]
async fn recovery_cli_creates_reopens_and_guards_the_schema_baseline() {
    let home = tempfile::tempdir().expect("home");
    let config = write_home(home.path(), 0, "schema-baseline-secret", None);
    let created = cli(home.path(), &["kill-switch", "status", "--json"]).await;
    assert_eq!(created.code, 0, "{}", created.stderr);
    assert_eq!(created.envelope()["via"], "database");

    let pool = db::init_pool(&config.db_path).await.expect("pool");
    let versions: Vec<i64> =
        sqlx::query_scalar("SELECT version FROM _sqlx_migrations ORDER BY version")
            .fetch_all(&pool)
            .await
            .expect("versions");
    let obsolete: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master WHERE name IN \
         ('command_approvals', 'sandbox_audit_log', 'idx_telegram_group_bindings_conversation', 'library_pins', \
         'learning_reviews', 'learning_issue_occurrences', 'learning_lessons', 'idx_global_learning_issue_key', \
         'main_questions', 'idx_main_questions_scope', 'idx_main_questions_escalated', \
         'output_seen', 'idx_telegram_outbox_message', 'variants', 'experiment_variants', \
         'trial_verdicts', 'trial_judgements', 'variant_promotions')",
    )
    .fetch_one(&pool)
    .await
    .expect("obsolete objects");
    assert_eq!(obsolete, 0);
    let reaction_ids: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM pragma_table_info('telegram_outbox') WHERE name='telegram_message_id'",
    )
    .fetch_one(&pool)
    .await
    .expect("telegram_outbox columns");
    assert_eq!(reaction_ids, 0);
    let question_checkpoint: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM pragma_table_info('dream_checkpoints') WHERE name='question_sequence'",
    )
    .fetch_one(&pool)
    .await
    .expect("dream_checkpoints columns");
    assert_eq!(question_checkpoint, 0);
    let retained_command_pins: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='command_artifact_pins'",
    )
    .fetch_one(&pool)
    .await
    .expect("retained command artifact pins");
    assert_eq!(retained_command_pins, 1);
    sqlx::query(
        "INSERT INTO projects (id,name,created_at,updated_at) VALUES ('kept','Kept','t','t')",
    )
    .execute(&pool)
    .await
    .expect("project");
    pool.close().await;

    let reopened = cli(home.path(), &["kill-switch", "status", "--json"]).await;
    assert_eq!(reopened.code, 0, "{}", reopened.stderr);
    let pool = db::init_pool(&config.db_path).await.expect("reopen pool");
    let kept: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM projects WHERE id='kept'")
        .fetch_one(&pool)
        .await
        .expect("kept project");
    assert_eq!(kept, 1);
    let seeds: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM conversations WHERE id='desktop'), \
         (SELECT COUNT(*) FROM telegram_runtime_status WHERE id=1)",
    )
    .fetch_one(&pool)
    .await
    .expect("startup seeds");
    assert_eq!(seeds, (1, 1));
    sqlx::query("INSERT INTO _sqlx_migrations (version,description,success,checksum,execution_time) VALUES (?,'future schema',1,X'00',0)")
        .bind(versions.last().expect("last version") + 1)
        .execute(&pool)
        .await
        .expect("future version");
    pool.close().await;

    let refused = cli(home.path(), &["kill-switch", "status", "--json"]).await;
    assert_ne!(refused.code, 0, "newer schema must be refused");
    assert!(backups(home.path()).is_empty(), "newer DB is never reset");
    let pool = db::init_pool(&config.db_path)
        .await
        .expect("preserved pool");
    let preserved: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM projects WHERE id='kept'")
        .fetch_one(&pool)
        .await
        .expect("preserved project");
    assert_eq!(preserved, 1);
    pool.close().await;

    let partial = tempfile::tempdir().expect("partial home");
    let config = write_home(partial.path(), 0, "partial-schema-secret", None);
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../common/migrations");
    let mut paths: Vec<_> = std::fs::read_dir(source)
        .expect("migration source")
        .map(|entry| entry.expect("migration").path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "sql"))
        .collect();
    paths.sort();
    let initial = tempfile::tempdir().expect("partial migrations");
    for path in paths.iter().take(2) {
        std::fs::copy(
            path,
            initial.path().join(path.file_name().expect("filename")),
        )
        .expect("copy initial migration");
    }
    let pool = db::init_pool(&config.db_path).await.expect("partial pool");
    sqlx::migrate::Migrator::new(initial.path())
        .await
        .expect("initial migrator")
        .run(&pool)
        .await
        .expect("initial tables");
    sqlx::query(
        "INSERT INTO projects (id,name,created_at,updated_at) VALUES ('partial','Partial','t','t')",
    )
    .execute(&pool)
    .await
    .expect("partial project");
    pool.close().await;
    let completed = cli(partial.path(), &["kill-switch", "status", "--json"]).await;
    assert_eq!(completed.code, 0, "{}", completed.stderr);
    assert!(
        backups(partial.path()).is_empty(),
        "partial DB is never reset"
    );
    let pool = db::init_pool(&config.db_path)
        .await
        .expect("completed pool");
    let partial_result: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM projects WHERE id='partial'), \
         (SELECT COUNT(*) FROM _sqlx_migrations)",
    )
    .fetch_one(&pool)
    .await
    .expect("completed migrations");
    assert_eq!(partial_result, (1, versions.len() as i64));
    pool.close().await;

    let legacy = tempfile::tempdir().expect("legacy home");
    let config = write_home(legacy.path(), 0, "legacy-schema-secret", None);
    let pool = db::init_pool(&config.db_path).await.expect("legacy pool");
    sqlx::raw_sql(
        "CREATE TABLE _sqlx_migrations (version INTEGER PRIMARY KEY); \
         INSERT INTO _sqlx_migrations VALUES (20260925172557), (20261004065455); \
         CREATE TABLE conversations (id TEXT PRIMARY KEY, title TEXT); \
         INSERT INTO conversations VALUES ('legacy', 'Legacy conversation');",
    )
    .execute(&pool)
    .await
    .expect("legacy schema");
    pool.close().await;
    let rebuilt = cli(legacy.path(), &["kill-switch", "status", "--json"]).await;
    assert_eq!(rebuilt.code, 0, "{}", rebuilt.stderr);
    let saved = backups(legacy.path());
    assert_eq!(saved.len(), 1);
    let pool = db::init_pool(&saved[0]).await.expect("backup pool");
    let title: String = sqlx::query_scalar("SELECT title FROM conversations WHERE id='legacy'")
        .fetch_one(&pool)
        .await
        .expect("legacy data");
    assert_eq!(title, "Legacy conversation");
    pool.close().await;
    let pool = db::init_pool(&config.db_path).await.expect("rebuilt pool");
    let titles: Vec<String> = sqlx::query_scalar("SELECT title FROM conversations")
        .fetch_all(&pool)
        .await
        .expect("fresh conversations");
    assert_eq!(titles, ["Desktop"]);
    let integrity: String = sqlx::query_scalar("PRAGMA integrity_check")
        .fetch_one(&pool)
        .await
        .expect("integrity");
    assert_eq!(integrity, "ok");
    pool.close().await;

    std::fs::write(
        Path::new(env!("CARGO_TARGET_TMPDIR")).join("schema_baseline.json"),
        serde_json::to_string_pretty(&json!({
            "versions": versions,
            "created": created.envelope(),
            "reopened": reopened.envelope(),
            "startupSeeds": seeds,
            "futureSchema": {"exitCode": refused.code, "error": refused.stderr, "preservedProjects": preserved},
            "partialSchema": {"preservedProjects": partial_result.0, "migrationCount": partial_result.1},
            "legacyBackup": {"title": title, "freshConversations": titles},
            "integrity": integrity,
        }))
        .expect("serialize evidence"),
    )
    .expect("write evidence");
}

#[tokio::test]
async fn workflow_name_upgrade_preserves_legacy_runtime_data_and_frozen_epochs() {
    let home = tempfile::tempdir().expect("upgrade home");
    let config = write_home(home.path(), 0, "workflow-upgrade-secret", None);
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../common/migrations");
    let mut paths: Vec<_> = std::fs::read_dir(source)
        .expect("migration source")
        .map(|entry| entry.expect("migration").path())
        .filter(|path| {
            path.extension().is_some_and(|extension| extension == "sql")
                && path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .and_then(|name| name.split('_').next())
                    .and_then(|version| version.parse::<i64>().ok())
                    .is_some_and(|version| version <= 20261005151819)
        })
        .collect();
    paths.sort();
    assert_eq!(paths.len(), 20, "legacy baseline migration set");
    let legacy_migrations = tempfile::tempdir().expect("legacy migration directory");
    for path in paths {
        std::fs::copy(
            &path,
            legacy_migrations
                .path()
                .join(path.file_name().expect("migration filename")),
        )
        .expect("copy legacy migration");
    }

    let pool = db::init_pool(&config.db_path)
        .await
        .expect("legacy database");
    sqlx::migrate::Migrator::new(legacy_migrations.path())
        .await
        .expect("legacy migrator")
        .run(&pool)
        .await
        .expect("create legacy schema");

    let frozen_layers = r#"{"l1_static":"old prefix","l2_slow":"old slow","l3_fast":"old fast","pinned":"frozen project files","learning":"old learning","team_learning":"old team learning"}"#;
    sqlx::query(
        "INSERT INTO prompt_epochs (id,digest,layers_json,agents_json,tool_digest,created_at,last_used_at) \
         VALUES ('legacy-epoch','legacy-digest',?,'[]','legacy-tools','created','used')",
    )
    .bind(frozen_layers)
    .execute(&pool)
    .await
    .expect("seed frozen Epoch");
    sqlx::query(
        "INSERT INTO plan_run_epochs (plan_id,epoch_id,bound_at) VALUES ('legacy-workflow','legacy-epoch','bound')",
    )
    .execute(&pool)
    .await
    .expect("seed workflow Epoch binding");

    sqlx::query(
        r#"INSERT INTO works (
             work_id,owner_id,command_id,request,criteria_json,admission_json,
             budget_limits_json,deadline_at,state,reason,work_version,event_cursor,created_at,updated_at
         ) VALUES (
             'legacy-workflow','legacy-owner','legacy-command','request','[]','{}',
             '{"id":"legacy-budget","max_attempts":2,"max_plan_nodes":7}',
             'deadline','queued','draft',1,1,'created','updated'
         )"#,
    )
    .execute(&pool)
    .await
    .expect("seed durable Workflow");
    sqlx::query(
        "INSERT INTO work_events (owner_id,work_id,cursor,event_type,payload_json,created_at) \
         VALUES ('legacy-owner','legacy-workflow',1,'workflow_created',?,'created')",
    )
    .bind(r#"{"planId":"legacy-workflow","planVersion":1,"uiTarget":"rushdino://plans/legacy-workflow"}"#)
    .execute(&pool)
    .await
    .expect("seed workflow event");
    sqlx::query(
        "INSERT INTO work_command_receipts (receipt_id,owner_id,work_id,command_id,operation, \
         payload_digest,verdict,response_json,committed_at) VALUES ('legacy-receipt','legacy-owner', \
         'legacy-workflow','legacy-command','work_graph','digest','accepted',?,'created')",
    )
    .bind(r#"{"planId":"legacy-workflow","planVersion":1,"uiTarget":"rushdino://plans/legacy-workflow"}"#)
    .execute(&pool)
    .await
    .expect("seed idempotent Workflow response");

    sqlx::query(
        "INSERT INTO cron_jobs (id,name,description,schedule_kind,schedule_payload,target_kind, \
         target_payload,created_at,updated_at) VALUES ('legacy-cron','legacy','legacy','every', \
         '{\"kind\":\"every\",\"interval_seconds\":60}','plan_run', \
         '{\"kind\":\"plan_run\",\"plan_id\":\"legacy-workflow\",\"input\":\"keep me\"}', \
         'created','updated')",
    )
    .execute(&pool)
    .await
    .expect("seed Workflow schedule");

    sqlx::query(
        "INSERT INTO trace_spans (span_id,trace_id,kind,name,status,plan_id,attributes_json,started_at,created_at) \
         VALUES ('plan_run_legacy-workflow','legacy-trace','plan_run','plan_run','ok','legacy-workflow', \
         '{\"planId\":\"legacy-workflow\"}','started','created')",
    )
    .execute(&pool)
    .await
    .expect("seed Workflow trace");
    sqlx::query(
        "INSERT INTO trace_daily_aggregates (day,project_id,agent_id,model,kind,span_count, \
         failure_count,failures_by_class_json,prompt_tokens,completion_tokens,cache_read_tokens, \
         cache_write_tokens,cost_micro_usd,created_at) VALUES ('day','','','','plan_run',1,0,'{}',0,0,0,0,0,'created')",
    )
    .execute(&pool)
    .await
    .expect("seed trace aggregate");
    sqlx::query(
        "INSERT INTO trace_purpose_rollups (day,kind,purpose,call_count,turn_count,failure_count, \
         failures_by_class_json,prompt_tokens,completion_tokens,cache_read_tokens,cache_write_tokens, \
         cost_micro_usd,prompt_breakdown_json,result_bytes,created_at) \
         VALUES ('day','llm_call','plan_node',1,1,0,'{}',0,0,0,0,0,'{}',0,'created')",
    )
    .execute(&pool)
    .await
    .expect("seed trace purpose aggregate");
    sqlx::query(
        "INSERT INTO issues (id,project_id,kind,key,occurrences,last_evidence_json,first_seen_at,last_seen_at) \
         VALUES ('legacy-issue',NULL,'spec_drift','legacy-workflow',1,?,'created','updated')",
    )
    .bind(r#"{"planId":"legacy-workflow","evidence":"keep me"}"#)
    .execute(&pool)
    .await
    .expect("seed Workflow spec drift evidence");
    sqlx::query(
        "INSERT INTO spend_ledger (reservation_id,day,origin,provider,model,decision,estimated_tokens, \
         estimated_cost_micro_usd,status,created_at) VALUES ('legacy-spend','day','plan_node','provider', \
         'model','allow',0,0,'reserved','created')",
    )
    .execute(&pool)
    .await
    .expect("seed legacy spend row");
    sqlx::query(
        "INSERT INTO tool_invocations (id,tool_call_id,agent_id,provider,model,selection_source,tool_name, \
         status,task_excerpt,arguments_excerpt,judge_status,created_at) VALUES ('legacy-invocation', \
         'legacy-call','main','provider','model','default','plan','succeeded','task','{}','not_ready','created')",
    )
    .execute(&pool)
    .await
    .expect("seed workflow tool invocation");
    sqlx::query(
        "INSERT INTO messages (id,conversation_id,role,content,created_at) \
         VALUES ('legacy-tool-message','desktop','assistant','tool call','created')",
    )
    .execute(&pool)
    .await
    .expect("seed persisted tool message");
    sqlx::query(
        "INSERT INTO tool_logs (id,message_id,tool_name,arguments,result,is_error,created_at) \
         VALUES ('legacy-tool-log','legacy-tool-message','plan','{}','{}',0,'created')",
    )
    .execute(&pool)
    .await
    .expect("seed workflow tool log");
    pool.close().await;

    let upgraded = cli(home.path(), &["kill-switch", "status", "--json"]).await;
    assert_eq!(upgraded.code, 0, "{}", upgraded.stderr);
    let pool = db::init_pool(&config.db_path)
        .await
        .expect("reopen upgraded database");

    let frozen: (String, String) =
        sqlx::query_as("SELECT layers_json,digest FROM prompt_epochs WHERE id='legacy-epoch'")
            .fetch_one(&pool)
            .await
            .expect("preserved frozen Epoch");
    assert_eq!(
        frozen,
        (frozen_layers.to_owned(), "legacy-digest".to_owned())
    );
    let frozen_layers: rushdino_agent::system_prompt::PromptLayers =
        serde_json::from_str(&frozen.0).expect("decode frozen Epoch layers");
    assert_eq!(frozen_layers.l1_static, "old prefix");
    assert_eq!(frozen_layers.project_context, "frozen project files");
    let budget_json: String =
        sqlx::query_scalar("SELECT budget_limits_json FROM works WHERE work_id='legacy-workflow'")
            .fetch_one(&pool)
            .await
            .expect("migrated Workflow limits JSON");
    let budget: rushdino_common::WorkflowLimits =
        serde_json::from_str(&budget_json).expect("decode migrated Workflow limits");
    assert_eq!(budget.id, "legacy-budget");
    assert_eq!(budget.max_attempts, 2);
    assert_eq!(budget.max_workflow_nodes, 7);
    let epoch_id: String = sqlx::query_scalar(
        "SELECT epoch_id FROM workflow_run_epochs WHERE workflow_id='legacy-workflow'",
    )
    .fetch_one(&pool)
    .await
    .expect("renamed Workflow Epoch binding");
    assert_eq!(epoch_id, "legacy-epoch");

    let span: (String, String, String) = sqlx::query_as(
        "SELECT kind,workflow_id,attributes_json FROM trace_spans WHERE span_id='plan_run_legacy-workflow'",
    )
    .fetch_one(&pool)
    .await
    .expect("renamed Workflow trace");
    let attrs: serde_json::Value = serde_json::from_str(&span.2).expect("trace attributes");
    assert_eq!(
        (&span.0, &span.1),
        (&"workflow_run".to_owned(), &"legacy-workflow".to_owned())
    );
    assert_eq!(attrs["workflowId"], "legacy-workflow");
    assert!(attrs.get("planId").is_none());
    let retained_span_id: String = sqlx::query_scalar(
        "SELECT span_id FROM trace_spans WHERE span_id='plan_run_legacy-workflow'",
    )
    .fetch_one(&pool)
    .await
    .expect("stable legacy Workflow run span ID");
    assert_eq!(retained_span_id, "plan_run_legacy-workflow");
    let aggregate_kind: String = sqlx::query_scalar("SELECT kind FROM trace_daily_aggregates")
        .fetch_one(&pool)
        .await
        .expect("renamed trace aggregate");
    assert_eq!(aggregate_kind, "workflow_run");
    let purpose: String = sqlx::query_scalar("SELECT purpose FROM trace_purpose_rollups")
        .fetch_one(&pool)
        .await
        .expect("renamed trace purpose");
    assert_eq!(purpose, "workflow_node");
    let evidence_json: String =
        sqlx::query_scalar("SELECT last_evidence_json FROM issues WHERE id='legacy-issue'")
            .fetch_one(&pool)
            .await
            .expect("renamed spec drift evidence");
    let evidence: serde_json::Value =
        serde_json::from_str(&evidence_json).expect("spec drift evidence JSON");
    assert_eq!(evidence["workflowId"], "legacy-workflow");
    assert_eq!(evidence["evidence"], "keep me");
    assert!(evidence.get("planId").is_none());

    let (target_kind, target_json): (String, String) =
        sqlx::query_as("SELECT target_kind,target_payload FROM cron_jobs WHERE id='legacy-cron'")
            .fetch_one(&pool)
            .await
            .expect("renamed cron target");
    let target: serde_json::Value = serde_json::from_str(&target_json).expect("cron target JSON");
    assert_eq!(target_kind, "workflow_run");
    assert_eq!(target["kind"], "workflow_run");
    assert_eq!(target["workflow_id"], "legacy-workflow");
    assert_eq!(target["input"], "keep me");
    assert!(target.get("plan_id").is_none());

    for query in [
        "SELECT payload_json FROM work_events WHERE work_id='legacy-workflow'",
        "SELECT response_json FROM work_command_receipts WHERE receipt_id='legacy-receipt'",
    ] {
        let encoded: String = sqlx::query_scalar(query)
            .fetch_one(&pool)
            .await
            .expect("migrated Workflow JSON");
        let value: serde_json::Value = serde_json::from_str(&encoded).expect("Workflow JSON");
        assert_eq!(value["workflowId"], "legacy-workflow");
        assert_eq!(value["workflowVersion"], 1);
        assert_eq!(value["uiTarget"], "rushdino://workflows/legacy-workflow");
        assert!(value.get("planId").is_none());
        assert!(value.get("planVersion").is_none());
    }

    let budget_tables: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master \
         WHERE name IN ('spend_ledger','project_limits','work_budget_ledger')",
    )
    .fetch_one(&pool)
    .await
    .expect("removed budget tables");
    assert_eq!(budget_tables, 0, "ADR 0033 drops the budget tables");
    let tool_name: String =
        sqlx::query_scalar("SELECT tool_name FROM tool_invocations WHERE id='legacy-invocation'")
            .fetch_one(&pool)
            .await
            .expect("renamed tool invocation");
    assert_eq!(tool_name, "workflow");
    let logged_tool_name: String =
        sqlx::query_scalar("SELECT tool_name FROM tool_logs WHERE id='legacy-tool-log'")
            .fetch_one(&pool)
            .await
            .expect("renamed tool log");
    assert_eq!(logged_tool_name, "workflow");
    let old_tables: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master WHERE name IN ('plan_run_epochs','idx_trace_spans_plan')",
    )
    .fetch_one(&pool)
    .await
    .expect("old Workflow schema aliases");
    assert_eq!(old_tables, 0);
    pool.close().await;
}
