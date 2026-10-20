//! The first dream after an upgrade starts from the history the server already had: dream
//! checkpoints are seeded at the newest message and tool invocation, so a long history costs
//! no Jev call, extraction or Observation (ADR 0035, #315).
//!
//! Failure scenarios this E2E guards:
//! - the first global or Project dream reads messages, follow-ups or failed tools stored before
//!   the upgrade;
//! - a turn after the upgrade is not dreamed.
//!
//! Writes `$CARGO_TARGET_TMPDIR/dreaming_upgrade.json`.
use std::path::Path;

use serde_json::{json, Value};

use crate::support::{
    dreaming::{is_stage, label_of, noul, DreamEnv},
    server::write_artifact,
};

/// First migration version that seeds dream checkpoints.
const SEED_VERSION: i64 = 20261020150000;
/// Marks every line stored before the upgrade.
const LEGACY: &str = "LEGACY_HISTORY";
const PROJECT: &str = "legacy-project";

/// Builds `home/data.db` with every migration before the seed and stores a global and a
/// Project conversation, each with a follow-up, and a failed tool call.
async fn seed_history(home: &Path) {
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("create test home");
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../common/migrations");
    let legacy = tempfile::tempdir().expect("legacy migration directory");
    for entry in std::fs::read_dir(source).expect("migration source") {
        let path = entry.expect("migration").path();
        let version = path
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.split('_').next())
            .and_then(|version| version.parse::<i64>().ok());
        if version.is_some_and(|version| version < SEED_VERSION) {
            std::fs::copy(&path, legacy.path().join(path.file_name().unwrap()))
                .expect("copy legacy migration");
        }
    }
    let pool = rushdino_common::db::init_pool(&home.join("data.db"))
        .await
        .expect("legacy database");
    sqlx::migrate::Migrator::new(legacy.path())
        .await
        .expect("legacy migrator")
        .run(&pool)
        .await
        .expect("legacy schema");
    let now = chrono::Utc::now().to_rfc3339();
    sqlx::query("INSERT INTO projects (id,name,created_at,updated_at) VALUES (?1,'Legacy',?2,?2)")
        .bind(PROJECT)
        .bind(&now)
        .execute(&pool)
        .await
        .expect("seed Project");
    for (conversation, project) in [
        ("legacy-main", None),
        ("legacy-project-chat", Some(PROJECT)),
    ] {
        sqlx::query(
            "INSERT INTO conversations (id,title,kind,owner_id,source,created_at,updated_at,project_id) \
             VALUES (?1,'Legacy','user','local','desktop',?2,?2,?3)",
        )
        .bind(conversation)
        .bind(&now)
        .bind(project)
        .execute(&pool)
        .await
        .expect("seed conversation");
        for (index, (role, content)) in [
            ("user", "Summarize the release."),
            ("assistant", "Here is a long summary."),
            ("user", "Actually, keep summaries short."),
        ]
        .into_iter()
        .enumerate()
        {
            sqlx::query(
                "INSERT INTO messages (id,conversation_id,role,content,created_at) \
                 VALUES (?1,?2,?3,?4,?5)",
            )
            .bind(format!("{conversation}-{index}"))
            .bind(conversation)
            .bind(role)
            .bind(format!("{LEGACY} {content}"))
            .bind(&now)
            .execute(&pool)
            .await
            .expect("seed message");
        }
        sqlx::query(
            "INSERT INTO tool_invocations (id,tool_call_id,conversation_id,agent_id,provider,model,\
             selection_source,tool_name,status,failure_kind,task_excerpt,arguments_excerpt,\
             judge_status,created_at) VALUES (?1,?1,?2,'main','recorded','recorded','default',\
             'legacy_tool','failed','timeout','','','skipped',?3)",
        )
        .bind(format!("{conversation}-tool"))
        .bind(conversation)
        .bind(&now)
        .execute(&pool)
        .await
        .expect("seed failed tool call");
    }
    pool.close().await;
}

#[tokio::test]
async fn the_first_dream_after_an_upgrade_reads_none_of_the_earlier_history() {
    let home = tempfile::tempdir().expect("temp home");
    seed_history(home.path()).await;
    let env = DreamEnv::start(home.path(), |_| {}).await;
    env.jev.answer_with(|name, _, state| match name {
        "feedback" => Some(noul(
            if state["follow_up"]
                .as_str()
                .unwrap_or_default()
                .contains("Actually")
            {
                0.9
            } else {
                0.05
            },
        )),
        "faithful" => Some(noul(0.9)),
        _ => None,
    });
    env.respond_with(|body| {
        if !is_stage(body, "extract") {
            return None;
        }
        let observations: Vec<Value> = label_of(body, "bullet points")
            .map(|label| json!({"source": label, "content": "Use bullet points."}))
            .into_iter()
            .collect();
        Some(json!({"observations": observations}).to_string())
    });

    let global = env.dream().await;
    assert_eq!(global["status"], "skipped", "{global}");
    let project = env.dream_of(PROJECT).await;
    assert_eq!(project["status"], "skipped", "{project}");

    env.say("Plan the week.", "Here is the plan.").await;
    env.say("Actually, use bullet points.", "Sure.").await;
    let after = env.dream().await;
    assert_eq!(after["status"], "completed", "{after}");
    let observations = env.observations(&after).await;
    let contents: Vec<&str> = observations
        .iter()
        .filter_map(|observation| observation["content"].as_str())
        .collect();
    assert_eq!(contents, ["Use bullet points."], "{observations:#?}");

    let jev = env.jev.requests.lock().unwrap().clone();
    let read_legacy = |requests: &[Value]| {
        requests
            .iter()
            .filter(|request| request.to_string().contains(LEGACY))
            .count()
    };
    assert_eq!(read_legacy(&jev), 0, "Jev read earlier history: {jev:#?}");
    let feedback = jev
        .iter()
        .filter(|request| request["questions"].get("feedback").is_some())
        .count();
    assert_eq!(feedback, 1, "{jev:#?}");
    // The propose stage still lists recent requests as near-miss candidates; extraction reads
    // only turns after the checkpoint.
    let extracted: Vec<Value> = env
        .llm
        .requests
        .lock()
        .unwrap()
        .iter()
        .filter(|body| is_stage(body, "extract"))
        .cloned()
        .collect();
    assert_eq!(extracted.len(), 1, "{extracted:#?}");
    assert_eq!(read_legacy(&extracted), 0, "the model read earlier history");
    write_artifact(
        "dreaming_upgrade.json",
        &json!({"dreams": [global, project, after], "observations": observations,
            "jevFeedbackQuestions": feedback}),
    );
}
