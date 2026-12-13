use super::*;

const HOME_LESSON: &str = "A trial on spare material reveals uneven ink coverage.";
const GROUP_LESSON: &str = "Checking grain direction prevents cracks along a paper fold.";
const PRIVATE_DRAFT: &str = "Alma keeps her printing plates at the north studio.";

pub(super) fn service_id<'a>(identity_list: &'a Value, key: &str) -> &'a str {
    identity_list["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["serviceKey"] == key)
        .and_then(|item| item["serviceIdentityId"].as_str())
        .unwrap()
}

#[tokio::test]
async fn personal_lessons_are_retained_without_leaking_into_home_or_group() {
    let home = tempfile::tempdir().unwrap();
    let (api, state, tg, _server, _llm, _telegram) = start_env(home.path()).await;
    let pool = state.pool();
    let main_id = rushdino_common::bot_identity::main_id(pool.as_ref())
        .await
        .unwrap();
    rushdino_agent::agent_task_memory::AgentTaskMemory::new(pool.clone())
        .save_bot_memory(&main_id, "Private seat note for the operator", "operator")
        .await
        .unwrap();
    pair_dm(&api, &tg, "main", 1, 777).await;
    tg.updates.lock().unwrap().push(group_membership_update(
        2,
        json!({"status":"left"}),
        json!({"status":"member"}),
    ));
    wait_for_telegram_cursor(&state, "main", 2).await;

    *tg.responder.lock().unwrap() = Some(Arc::new(|body| {
        let last = support::text_of(body["messages"].as_array()?.last()?);
        if let Ok(input) = serde_json::from_str::<Value>(&last) {
            if let Some(draft) = input["proposed_lesson"].as_str() {
                return Some(json!({"approved": draft != PRIVATE_DRAFT}).to_string());
            }
            if let Some(question) = input["question"].as_str() {
                let lesson = if question.contains("studio-only") {
                    Some(HOME_LESSON)
                } else if question.contains("member-only") {
                    Some(GROUP_LESSON)
                } else if question.contains("personal detail") {
                    Some(PRIVATE_DRAFT)
                } else {
                    None
                };
                return Some(json!({"lesson": lesson}).to_string());
            }
        }
        Some("I tested the sample and checked the result.".into())
    }));
    desktop_turn(
        &api,
        &state,
        "main",
        "studio-only job. Trial prints on spare paper exposed uneven ink.",
    )
    .await;
    desktop_turn(
        &api,
        &state,
        "main",
        "Keep this personal detail in our conversation.",
    )
    .await;
    rushdino_server::run_dream_for_tests(&state).await.unwrap();

    let group_question = "member-only workshop. Checking the grain stopped the paper cracking.";
    tg.updates.lock().unwrap().push(group_update(
        3,
        10,
        json!({"id":55,"is_bot":false,"first_name":"Anna"}),
        group_question,
    ));
    let group = provider_request(&tg, group_question, false).await;
    assert_request_contains(
        &group,
        &[],
        &[
            HOME_LESSON,
            "studio-only job",
            PRIVATE_DRAFT,
            "personal detail",
            "Private seat note for the operator",
        ],
    );
    let delivered = support::eventually(
        || async {
            sqlx::query_scalar::<_,bool>(
            "SELECT EXISTS(SELECT 1 FROM channel_messages WHERE direction='out' AND state='sent')",
        ).fetch_one(state.pool().as_ref()).await.unwrap()
        },
        |done| *done,
    )
    .await;
    assert!(delivered);
    rushdino_server::run_dream_for_tests(&state).await.unwrap();
    desktop_turn(&api, &state, "main", "How should we fold the next sample?").await;
    let office = provider_request(&tg, "How should we fold", false).await;
    assert_request_contains(
        &office,
        &[],
        &[
            GROUP_LESSON,
            HOME_LESSON,
            "Private seat note for the operator",
            "member-only workshop",
        ],
    );
    let lessons: Vec<String> =
        sqlx::query_scalar("SELECT lesson FROM bot_personal_lessons WHERE bot_id=(SELECT id FROM bots WHERE is_main=1)")
            .fetch_all(pool.as_ref())
            .await
            .unwrap();
    for expected in [GROUP_LESSON, HOME_LESSON] {
        assert!(
            lessons.iter().any(|lesson| lesson == expected),
            "{lessons:?}"
        );
    }
    let rejected: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM runtime_runs r JOIN bot_experience_processed p
         ON p.request_id='run:' || r.id AND p.bot_id=(SELECT id FROM bots WHERE is_main=1)
         WHERE r.input_text LIKE '%personal detail%' AND p.lesson IS NULL)",
    )
    .fetch_one(pool.as_ref())
    .await
    .unwrap();
    assert!(
        rejected,
        "an independently rejected draft must stay out of future prompts"
    );
    let account_id: String = sqlx::query_scalar("SELECT id FROM bots WHERE is_main=1")
        .fetch_one(pool.as_ref())
        .await
        .unwrap();
    let receipt: String = sqlx::query_scalar(
        "SELECT agent_message_id FROM channel_message_turns WHERE bot_id=(SELECT id FROM bots WHERE is_main=1) LIMIT 1",
    )
    .fetch_one(pool.as_ref())
    .await
    .unwrap();
    let identities = api.get("/api/agents/main/service-identities").await;
    assert_eq!(identities["accountId"], account_id);
    let telegram = service_id(&identities, "telegram");
    let desktop = service_id(&identities, "desktop");
    assert_ne!(telegram, desktop);
    assert_request_contains(&group, &[&receipt], &[desktop, telegram, &account_id]);
    assert_request_contains(&office, &[], &[&receipt, telegram, desktop, &account_id]);
}
