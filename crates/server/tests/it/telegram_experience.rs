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
async fn maintenance_does_not_extract_lessons_or_leak_between_home_and_group() {
    let home = tempfile::tempdir().unwrap();
    let (api, state, tg, _server, _llm, _telegram) = start_env(home.path()).await;
    let pool = state.pool();
    let main_id = rushdino_common::bot_identity::main_id(pool.as_ref())
        .await
        .unwrap();
    const PRIVATE_NOTE: &str = "The bindery workshop stores its private stock in locker 452.";
    sqlx::query(
        "INSERT INTO memory_lessons (id, scope, owner, content, provenance, updated_at)
         VALUES ('bindery-note', 'bot:' || ?1, ?1, ?2, 'operator', datetime('now'))",
    )
    .bind(&main_id)
    .bind(PRIVATE_NOTE)
    .execute(pool.as_ref())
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

    let group_question =
        "member-only bindery workshop. Checking the grain stopped the paper cracking.";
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
            PRIVATE_NOTE,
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
    desktop_turn(
        &api,
        &state,
        "main",
        "Where does the bindery workshop store its private stock?",
    )
    .await;
    let office = provider_request(&tg, "Where does the bindery workshop", false).await;
    assert_request_contains(
        &office,
        &[PRIVATE_NOTE],
        &[GROUP_LESSON, HOME_LESSON, "member-only bindery workshop"],
    );
    let lessons: Vec<String> = sqlx::query_scalar(
        "SELECT content FROM memory_lessons WHERE owner=?1 AND removed_at IS NULL",
    )
    .bind(&main_id)
    .fetch_all(pool.as_ref())
    .await
    .unwrap();
    assert_eq!(lessons, [PRIVATE_NOTE], "Dreaming must not author lessons");
    let processed: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM bot_experience_processed")
        .fetch_one(pool.as_ref())
        .await
        .unwrap();
    assert_eq!(processed, 0);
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
    let identities = api.get("/api/bots/main/service-identities").await;
    assert_eq!(identities["accountId"], account_id);
    let telegram = service_id(&identities, "telegram");
    let desktop = service_id(&identities, "desktop");
    assert_ne!(telegram, desktop);
    assert_request_contains(&group, &[&receipt], &[desktop, telegram, &account_id]);
    assert_request_contains(&office, &[], &[&receipt, telegram, desktop, &account_id]);
}

#[tokio::test]
async fn telegram_groups_keep_conflicting_preferences_and_reject_outsider_edits() {
    const FIRST: &str = "Send invoices in English";
    const SECOND: &str = "Send invoices in Vietnamese";
    let home = tempfile::tempdir().unwrap();
    let (api, state, tg, _server, _llm, _telegram) = start_env(home.path()).await;
    pair_dm(&api, &tg, "main", 1, 777).await;
    for (update, chat) in [(2, -500), (3, -600)] {
        let mut joined =
            group_membership_update(update, json!({"status":"left"}), json!({"status":"member"}));
        joined["my_chat_member"]["chat"]["id"] = json!(chat);
        joined["my_chat_member"]["chat"]["type"] = json!("group");
        tg.updates.lock().unwrap().push(joined);
        wait_for_telegram_cursor(&state, "main", update).await;
    }

    // Real Telegram turns go through the provider, memory tool and channel seat checks.
    // Both chats use the same owner and bot. Only the Telegram chat ID distinguishes them.
    let send = |update: i64, chat: i64, sender: i64, prompt: &'static str, args: Value| {
        let tg = &tg;
        async move {
            *tg.tool_responder.lock().unwrap() = Some(Arc::new(move |body| {
                let last = body["messages"].as_array()?.last()?;
                (last["role"] == "user" && current_channel_message(last).as_deref() == Some(prompt))
                    .then(|| json!({"tool":"memory","args":args}))
            }));
            let mut inbound = group_update(
                update,
                update + 100,
                json!({"id":sender,"is_bot":false}),
                prompt,
            );
            inbound["message"]["chat"]["id"] = json!(chat);
            tg.updates.lock().unwrap().push(inbound);
            provider_request(tg, prompt, true).await
        }
    };
    for (update, chat, preference) in [(4, -500, FIRST), (5, -600, SECOND)] {
        let saved = send(
            update,
            chat,
            777,
            preference,
            json!({"action":"save","kind":"instruction","content":preference}),
        )
        .await;
        let result = support::text_of(saved["messages"].as_array().unwrap().last().unwrap());
        assert!(result.contains(preference), "{result}");
    }
    let id: String = sqlx::query_scalar(
        "SELECT id FROM channel_memory_items WHERE kind='instruction' AND text=?",
    )
    .bind(FIRST)
    .fetch_one(state.pool().as_ref())
    .await
    .unwrap();
    let rejected = send(
        6,
        -500,
        55,
        "Switch invoices to French",
        json!({"action":"update","id":id,"content":"Send invoices in French"}),
    )
    .await;
    assert_request_contains(&rejected, &["only the operator or staff"], &[SECOND]);

    for (update, chat, prompt, own, foreign) in [
        (7, -500, "Check the first invoice preference", FIRST, SECOND),
        (
            8,
            -600,
            "Check the second invoice preference",
            SECOND,
            FIRST,
        ),
    ] {
        let request = send(
            update,
            chat,
            55,
            prompt,
            json!({"action":"search","query":"invoices"}),
        )
        .await;
        assert_request_contains(&request, &[own], &[foreign]);
        let result = support::text_of(request["messages"].as_array().unwrap().last().unwrap());
        assert!(
            result.contains(own) && !result.contains("French"),
            "{result}"
        );
    }
}
