use super::*;
use rushdino_common::AppConfig;

async fn setup() -> (tempfile::TempDir, OrchestrationService, String) {
    let home = tempfile::tempdir().unwrap();
    let pool = rushdino_common::db::init_pool(&home.path().join("work.db"))
        .await
        .unwrap();
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    let config = AppConfig {
        data_dir: home.path().to_path_buf(),
        ..Default::default()
    };
    let service = OrchestrationService::new(&config, &pool).await.unwrap();
    sqlx::query("INSERT INTO projects(id,name,path,created_at,updated_at) VALUES('p-a','p-a',?,'now','now')")
        .bind(home.path().to_string_lossy().into_owned())
        .execute(&pool)
        .await
        .unwrap();
    let owner = service.graph_owner().unwrap().to_owned();
    (home, service, owner)
}

fn idea(command: &str, text: &str) -> TaskIdeaInput {
    serde_json::from_value(json!({
        "commandId": command, "expectedVersion": 0, "projectId": "p-a", "idea": text,
    }))
    .unwrap()
}

fn command(task: &Value, action: &str, extra: Value) -> TaskCommand {
    let mut body = json!({
        "commandId": format!("{action}-{}", task["version"]),
        "expectedVersion": task["version"],
        "action": action,
    });
    body.as_object_mut()
        .unwrap()
        .extend(extra.as_object().cloned().unwrap_or_default());
    serde_json::from_value(body).unwrap()
}

/// Puts the Preparation where Rex's call would leave it.
async fn rex_left(service: &OrchestrationService, task: &Value, prep: &str, questions: Value) {
    let task_state = if matches!(prep, "asking" | "proposed") {
        "needs_attention"
    } else {
        "planning"
    };
    let proposal = (prep == "proposed").then(|| {
        json!({"title":"Release notes people read","request":"Write 0.9.2 notes for people upgrading.","criteria":["Leads with three changes"],"processId":null}).to_string()
    });
    sqlx::query(
        "UPDATE task_preparations SET state=?,questions_json=?,proposal_json=? WHERE task_id=?",
    )
    .bind(prep)
    .bind(questions.to_string())
    .bind(proposal)
    .bind(task["id"].as_str())
    .execute(service.store.pool())
    .await
    .unwrap();
    sqlx::query("UPDATE tasks SET state=?,version=version+1 WHERE task_id=?")
        .bind(task_state)
        .bind(task["id"].as_str())
        .execute(service.store.pool())
        .await
        .unwrap();
}

fn two_questions() -> Value {
    json!([
        {"id":"q1","prompt":"Who reads them?","options":["People upgrading","Contributors"],"state":"pending","answer":null},
        {"id":"q2","prompt":"Which tone?","options":[],"state":"pending","answer":null},
    ])
}

async fn fresh(service: &OrchestrationService, owner: &str, id: &str) -> Value {
    service.get_task(owner, None, id).await.unwrap()
}

#[tokio::test]
async fn an_idea_starts_preparation_without_criteria_and_replays_its_command() {
    let (_home, service, owner) = setup().await;
    let task = service
        .create_task_idea(
            &owner,
            None,
            idea("idea", "  Our release notes feel thin.\nMore."),
        )
        .await
        .unwrap();
    assert_eq!(task["state"], "planning");
    assert_eq!(task["source"], "idea");
    assert_eq!(task["title"], "Our release notes feel thin.");
    assert_eq!(task["criteria"], json!([]));
    assert_eq!(task["preparation"]["state"], "reading");
    assert_eq!(task["phases"], json!([]));

    let replay = service
        .create_task_idea(
            &owner,
            None,
            idea("idea", "Our release notes feel thin.\nMore."),
        )
        .await
        .unwrap();
    assert_eq!(replay["id"], task["id"]);
    assert_eq!(replay["replayed"], true);
    let changed = service
        .create_task_idea(&owner, None, idea("idea", "Something else"))
        .await
        .unwrap_err();
    assert!(
        changed.to_string().contains("command_content_conflict"),
        "{changed}"
    );

    let mut unknown = idea("ctx", "Use the changelog");
    unknown.context = vec![ContextRef {
        root: "nowhere".into(),
        path: "CHANGELOG.md".into(),
    }];
    let refused = service
        .create_task_idea(&owner, None, unknown)
        .await
        .unwrap_err();
    assert!(refused.to_string().contains("Library"), "{refused}");

    let written = service
        .get_task(&owner, None, task["id"].as_str().unwrap())
        .await
        .unwrap();
    assert!(written["preparation"].is_object());
}

#[tokio::test]
async fn answers_settle_one_question_at_a_time_then_rex_proposes() {
    let (_home, service, owner) = setup().await;
    let task = service
        .create_task_idea(&owner, None, idea("answers", "Better release notes"))
        .await
        .unwrap();
    let id = task["id"].as_str().unwrap().to_owned();
    let early = service
        .command_task(
            &owner,
            None,
            &id,
            &command(
                &task,
                "answer",
                json!({"questionId":"q1","answer":"People upgrading"}),
            ),
        )
        .await
        .unwrap_err();
    assert!(
        early.to_string().contains("preparation_not_asking"),
        "{early}"
    );

    rex_left(&service, &task, "asking", two_questions()).await;
    let task = fresh(&service, &owner, &id).await;
    for (extra, expected) in [
        (
            json!({"questionId":"q1","answer":"x","skip":true}),
            "not both",
        ),
        (json!({"questionId":"q1"}), "not both"),
        (json!({"questionId":"q9","answer":"x"}), "not found"),
    ] {
        let error = service
            .command_task(&owner, None, &id, &command(&task, "answer", extra))
            .await
            .unwrap_err();
        assert!(
            error.to_string().to_lowercase().contains(expected),
            "{error}"
        );
    }
    let resumed = service
        .command_task(&owner, None, &id, &command(&task, "resume", json!({})))
        .await
        .unwrap_err();
    assert!(
        resumed
            .to_string()
            .contains("preparation_waits_for_operator"),
        "{resumed}"
    );

    let task = service
        .command_task(
            &owner,
            None,
            &id,
            &command(
                &task,
                "answer",
                json!({"questionId":"q1","answer":"People upgrading"}),
            ),
        )
        .await
        .unwrap();
    assert_eq!(task["state"], "needs_attention", "one question still waits");
    assert_eq!(task["preparation"]["questions"][0]["state"], "answered");
    let again = service
        .command_task(
            &owner,
            None,
            &id,
            &command(&task, "answer", json!({"questionId":"q1","answer":"Both"})),
        )
        .await
        .unwrap_err();
    assert!(
        again.to_string().contains("question_not_pending"),
        "{again}"
    );

    let task = service
        .command_task(
            &owner,
            None,
            &id,
            &command(&task, "answer", json!({"questionId":"q2","skip":true})),
        )
        .await
        .unwrap();
    assert_eq!(task["state"], "planning");
    assert_eq!(task["preparation"]["state"], "proposing");
    assert!(task["reason"].is_null(), "{task}");
    assert_eq!(task["preparation"]["questions"][1]["state"], "skipped");
}

#[tokio::test]
async fn approving_the_edited_proposal_starts_phase_one() {
    let (_home, service, owner) = setup().await;
    let task = service
        .create_task_idea(&owner, None, idea("approve", "Better release notes"))
        .await
        .unwrap();
    let id = task["id"].as_str().unwrap().to_owned();
    let proposal = json!({"proposal":{"title":"Release notes people read","request":"Write the notes.","criteria":["Leads with three changes"," Every break has a migration step "],"processId":null}});
    let early = service
        .command_task(
            &owner,
            None,
            &id,
            &command(&task, "approve", proposal.clone()),
        )
        .await
        .unwrap_err();
    assert!(early.to_string().contains("proposal_not_ready"), "{early}");

    rex_left(&service, &task, "proposed", json!([])).await;
    let task = fresh(&service, &owner, &id).await;
    let agent = rushdino_agent::caller::Caller {
        actor: "rex".into(),
        project: Some("p-a".into()),
        ..Default::default()
    };
    let refused = service
        .command_task(
            &owner,
            Some(&agent),
            &id,
            &command(&task, "approve", proposal.clone()),
        )
        .await
        .unwrap_err();
    assert!(
        refused.to_string().contains("Only the operator"),
        "{refused}"
    );
    let empty = service
        .command_task(
            &owner,
            None,
            &id,
            &command(
                &task,
                "approve",
                json!({"proposal":{"title":"t","request":"r","criteria":[]}}),
            ),
        )
        .await
        .unwrap_err();
    assert!(empty.to_string().contains("Done when"), "{empty}");
    let missing = service
        .command_task(
            &owner,
            None,
            &id,
            &command(
                &task,
                "approve",
                json!({"proposal":{"title":"t","request":"r","criteria":["c"],"processId":"nope"}}),
            ),
        )
        .await
        .unwrap_err();
    assert!(missing.to_string().contains("Workflow"), "{missing}");
    let stray = service
        .command_task(
            &owner,
            None,
            &id,
            &command(&task, "cancel", proposal.clone()),
        )
        .await
        .unwrap_err();
    assert!(
        stray.to_string().contains("takes no answer or proposal"),
        "{stray}"
    );

    let started = service
        .command_task(&owner, None, &id, &command(&task, "approve", proposal))
        .await
        .unwrap();
    assert_eq!(started["state"], "planning");
    assert!(started["reason"].is_null(), "{started}");
    assert_eq!(started["title"], "Release notes people read");
    assert_eq!(
        started["criteria"],
        json!([
            "Leads with three changes",
            "Every break has a migration step"
        ])
    );
    assert_eq!(started["workflowSelection"], "auto");
    assert_eq!(started["preparation"]["state"], "approved");
    assert_eq!(
        started["preparation"]["proposal"]["request"], "Write 0.9.2 notes for people upgrading.",
        "Rex's proposal is kept beside the approved one"
    );
    assert_eq!(
        started["preparation"]["approved"]["request"],
        "Write the notes."
    );
    let phases: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM task_phases WHERE task_id=? AND ordinal=0")
            .bind(&id)
            .fetch_one(service.store.pool())
            .await
            .unwrap();
    assert_eq!(phases, 1);
}

#[tokio::test]
async fn cancel_ends_preparation_and_a_failed_call_resumes_with_rex() {
    let (_home, service, owner) = setup().await;
    let task = service
        .create_task_idea(&owner, None, idea("fail", "Better release notes"))
        .await
        .unwrap();
    let id = task["id"].as_str().unwrap().to_owned();
    service
        .task_attention(&owner, &id, "The model provider timed out.")
        .await
        .unwrap();
    let task = fresh(&service, &owner, &id).await;
    assert_eq!(task["state"], "needs_attention");
    let task = service
        .command_task(&owner, None, &id, &command(&task, "resume", json!({})))
        .await
        .unwrap();
    assert_eq!(task["state"], "planning");
    assert_eq!(task["preparation"]["state"], "reading");

    let cancelled = service
        .command_task(&owner, None, &id, &command(&task, "cancel", json!({})))
        .await
        .unwrap();
    assert_eq!(cancelled["state"], "cancelled");
    assert_eq!(cancelled["preparation"]["state"], "cancelled");
}

#[tokio::test]
async fn unsupported_policy_cannot_start_idea_preparation() {
    let (_home, service, owner) = setup().await;
    let caller = rushdino_agent::caller::Caller {
        actor: "main".into(),
        permission_policy: rushdino_agent::caller::PermissionPolicy::FullAccess,
        ..Default::default()
    };
    let error = service
        .create_task_idea(
            &owner,
            Some(&caller),
            idea("unsupported", "Prepare release notes"),
        )
        .await
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("permission policy is not supported"),
        "{error}"
    );
}

#[tokio::test]
async fn idea_keeps_its_authenticated_telegram_run_origin() {
    let (_home, service, owner) = setup().await;
    let pool = service.store.pool();
    sqlx::query("INSERT INTO conversations(id,title,kind,owner_id,source,created_at,updated_at) VALUES('telegram-idea','Telegram','user','local','telegram','now','now')").execute(pool).await.unwrap();
    sqlx::query("INSERT INTO runtime_runs(id,kind,state,conversation_id,title,provider,model,created_at,updated_at) VALUES('idea-run','assistant','running','telegram-idea','test','test','test','now','now')").execute(pool).await.unwrap();
    sqlx::query("INSERT INTO telegram_chat_bindings(bot_id,chat_id,user_id,conversation_id,created_at) VALUES(123,42,42,'telegram-idea','now')").execute(pool).await.unwrap();
    sqlx::query("INSERT INTO telegram_updates(bot_id,update_id,chat_id,user_id,conversation_id,state,run_id,created_at,updated_at,chat_type) VALUES(123,1,42,42,'telegram-idea','running','idea-run','now','now','private')").execute(pool).await.unwrap();
    let caller = Caller {
        actor: "main".into(),
        turn: rushdino_agent::caller::Turn::Main,
        run: Some("idea-run".into()),
        conversation: Some("telegram-idea".into()),
        ..Default::default()
    };
    let task = service
        .create_task_idea(&owner, Some(&caller), idea("tg-idea", "Prepare a release"))
        .await
        .unwrap();
    assert_eq!(task["originConversationId"], "telegram-idea");
    let replay = service
        .create_task_idea(&owner, Some(&caller), idea("tg-idea", "Prepare a release"))
        .await
        .unwrap();
    assert_eq!(replay["id"], task["id"]);
    assert_eq!(replay["originConversationId"], "telegram-idea");
}
