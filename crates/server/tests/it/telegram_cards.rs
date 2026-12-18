use super::*;

#[tokio::test]
async fn channel_send_cards_reach_group_and_paired_dm() {
    const GROUP: &str = "Ask the group whether to meet on Monday";
    const DM: &str = "Help me decide when to meet privately";
    let home = tempfile::tempdir().expect("home");
    let (api, state, tg, _server, _llm, _tg_server) = start_env(home.path()).await;
    pair_dm(&api, &tg, "main", 1, 777).await;
    wait_for_telegram_cursor(&state, "main", 1).await;
    tg.sent_deliveries.lock().unwrap().clear();
    let mut joined =
        group_membership_update(2, json!({"status":"left"}), json!({"status":"member"}));
    joined["my_chat_member"]["chat"]["type"] = json!("group");
    tg.updates.lock().unwrap().push(joined);
    wait_for_telegram_cursor(&state, "main", 2).await;
    let (status, created) = api.call(Method::POST, "/api/agents", Some(json!({
        "name": "sales", "description": "Answers customers", "systemPrompt": "You are Sales.",
        "inboxEnabled": true, "create": true, "greet": false
    }))).await;
    assert!(status.is_success(), "{created}");
    let (status, connected) = api
        .call(
            Method::PUT,
            "/api/agents/sales/telegram",
            Some(json!({"botToken": SECOND_TOKEN})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{connected}");
    let mut joined =
        group_membership_update(1, json!({"status":"left"}), json!({"status":"member"}));
    joined["my_chat_member"]["chat"]["type"] = json!("group");
    tg.second_updates.lock().unwrap().push(joined);
    wait_for_telegram_cursor(&state, "sales", 1).await;

    let action_attempts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let attempts = action_attempts.clone();
    *tg.tool_responder.lock().unwrap() = Some(Arc::new(move |body| {
        let messages = body["messages"].as_array()?;
        let last = messages.last()?;
        if last["role"] == "tool" {
            // A post held by the grounding check: the bot confirms by sending it again.
            if !support::text_of(last).contains("Not sent yet") {
                return None;
            }
            let call = &messages[messages.len() - 2]["tool_calls"][0]["function"];
            let args: Value = serde_json::from_str(call["arguments"].as_str()?).ok()?;
            return Some(json!({"tool": call["name"], "args": args}));
        }
        let input = support::text_of(last);
        if input.contains("Group question") && input.contains("selected") {
            attempts.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            return Some(
                json!({"tool":"bash", "args":{"command":"touch callback-authority-marker"}}),
            );
        }
        let text = if input.contains("Private question") && input.contains("selected") {
            "Second question"
        } else if input.contains(GROUP) {
            "Group question"
        } else if input.contains(DM) {
            "Private question"
        } else {
            return None;
        };
        Some(json!({"tool":"channel_send", "args": {
            "text": text,
            "buttons": [[{"text":"Yes", "value":"yes"}, {"text":"Docs", "url":"https://example.com/docs"}]]
        }}))
    }));
    *tg.responder.lock().unwrap() = Some(Arc::new(|_| Some("[NO_REPLY]".to_owned())));
    tg.updates.lock().unwrap().push(group_update(
        3,
        100,
        json!({"id":777,"is_bot":false}),
        GROUP,
    ));
    let group = support::eventually(
        || async { tg.sent_deliveries.lock().unwrap().clone() },
        |v| v.iter().any(|(_, b)| b["text"] == "Group question"),
    )
    .await;
    assert!(
        group.iter().any(|(_, b)| b["text"] == "Group question"),
        "group card missing: {group:?}"
    );
    let group_request = provider_request(&tg, GROUP, false).await;
    // The docs link was in nothing the group or the bot had read, so the post was held once and
    // went out when the bot sent it again; the operator's paired DM is never checked.
    let holds: Vec<String> = tg
        .requests
        .lock()
        .unwrap()
        .iter()
        .filter_map(|request| request["messages"].as_array()?.last().cloned())
        .filter(|last| last["role"] == "tool")
        .map(|last| support::text_of(&last))
        .filter(|text| text.contains("Not sent yet"))
        .collect();
    assert!(
        !holds.is_empty()
            && holds
                .iter()
                .all(|hold| hold.contains("`https://example.com/docs`")),
        "{holds:?}"
    );
    // How to offer choices travels with `channel_send` itself, not with the turn's text.
    assert!(
        group_request["tools"]
            .to_string()
            .contains("one clearly labeled button each"),
        "channel_send guidance missing: {}",
        group_request["tools"]
    );
    push_dm(&tg, 4, 777, DM);
    let deliveries = support::eventually(
        || async { tg.sent_deliveries.lock().unwrap().clone() },
        |v| v.iter().any(|(_, b)| b["text"] == "Private question"),
    )
    .await;
    for (chat, text) in [(-500, "Group question"), (777, "Private question")] {
        let matching: Vec<_> = deliveries
            .iter()
            .filter(|(_, b)| b["text"] == text)
            .collect();
        assert_eq!(
            matching.len(),
            1,
            "expected one card for {text}: {deliveries:?}"
        );
        let (account, body) = matching[0];
        assert_eq!(account, &format!("bot{VALID_TOKEN}"));
        assert_eq!(body["chat_id"], chat);
        let rows = body["reply_markup"]["inline_keyboard"]
            .as_array()
            .expect("inline keyboard");
        assert_eq!(rows.len(), 1);
        let row = rows[0].as_array().unwrap();
        assert_eq!(row.len(), 2);
        assert_eq!(row[0]["text"], "Yes");
        let data = row[0]["callback_data"].as_str().expect("callback data");
        assert!(!data.is_empty() && data.len() <= 64);
        assert_ne!(data, "yes", "callback data must be generated by the server");
        assert_eq!(
            row[1],
            json!({"text":"Docs", "url":"https://example.com/docs"})
        );
    }

    // Telegram reports the message ID returned by its send operation.
    let group_message_id = support::eventually(|| async {
        sqlx::query_scalar::<_, String>("SELECT platform_message_id FROM channel_messages WHERE direction='out' AND text='Group question' AND state='sent'")
            .fetch_optional(state.pool().as_ref()).await.unwrap()
    }, Option::is_some).await.expect("group delivery was not committed").parse::<i64>().unwrap();
    let token = deliveries
        .iter()
        .find(|(_, b)| b["text"] == "Group question")
        .unwrap()
        .1["reply_markup"]["inline_keyboard"][0][0]["callback_data"]
        .as_str()
        .unwrap()
        .to_owned();
    let callback = |update, id: &str, message_id, sender| {
        json!({
            "update_id": update,
            "callback_query": {"id":id, "from":{"id":sender,"is_bot":false,"first_name":"Customer"},
                "message":{"message_id":message_id,"chat":{"id":-500,"type":"group","title":"VIP customers"}},
                "data":token}
        })
    };
    for event in [
        callback(5, "forged", group_message_id + 100, 55),
        callback(6, "click-one", group_message_id, 55),
        callback(7, "click-one", group_message_id, 55),
        callback(8, "click-two", group_message_id, 777),
    ] {
        tg.updates.lock().unwrap().push(event);
    }
    wait_for_telegram_cursor(&state, "main", 8).await;
    let turns = support::eventually(|| async {
        sqlx::query_as::<_, (String, String, String, String)>("SELECT m.platform_message_id, m.sender_user_id, m.text, t.bot_id FROM channel_messages m JOIN channel_message_turns t ON t.inbound_id=m.id WHERE m.platform_message_id LIKE 'callback:%' ORDER BY m.platform_message_id")
            .fetch_all(state.pool().as_ref()).await.unwrap()
    }, |rows| rows.len() >= 2).await;
    assert_eq!(
        turns.len(),
        2,
        "forged or replayed callbacks created turns: {turns:?}"
    );
    for (row, id, sender) in [
        (&turns[0], "callback:click-one", "55"),
        (&turns[1], "callback:click-two", "777"),
    ] {
        assert_eq!(row.0, id);
        assert_eq!(row.1, sender);
        assert_eq!(
            row.3,
            rushdino_common::bot_identity::main_id(state.pool().as_ref())
                .await
                .unwrap()
        );
        assert!(
            row.2.contains("Group question") && row.2.contains("Yes") && row.2.contains("yes"),
            "selection missing from {}",
            row.2
        );
    }
    let finished = support::eventually(|| async {
        sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM channel_message_turns t JOIN channel_messages m ON m.id=t.inbound_id JOIN agent_messages a ON a.id=t.agent_message_id WHERE m.platform_message_id='callback:click-two' AND a.state='processed')")
            .fetch_one(state.pool().as_ref()).await.unwrap()
    }, |done| *done).await;
    assert!(finished, "operator callback turn did not complete");
    assert!(
        action_attempts.load(std::sync::atomic::Ordering::SeqCst) >= 2,
        "the callback turns did not attempt the command"
    );
    assert!(
        !rushdino_common::init::work_dir(home.path())
            .join("callback-authority-marker")
            .exists(),
        "a group click conferred private operator action authority"
    );
    let answers = tg.callback_answers.lock().unwrap().clone();
    for id in ["forged", "click-one", "click-two"] {
        assert!(
            answers
                .iter()
                .any(|(account, body)| account == &format!("bot{VALID_TOKEN}")
                    && body["callback_query_id"] == id),
            "missing acknowledgement for {id}: {answers:?}"
        );
    }

    // A paired-DM click is a fresh turn, with the real clicker and choice.
    provider_request(&tg, DM, true).await;
    let dm_message_id = tg
        .sent_receipts
        .lock()
        .unwrap()
        .iter()
        .find(|(chat, _, text)| *chat == 777 && text == "Private question")
        .unwrap()
        .1;
    let dm_token = deliveries
        .iter()
        .find(|(_, b)| b["text"] == "Private question")
        .unwrap()
        .1["reply_markup"]["inline_keyboard"][0][0]["callback_data"]
        .as_str()
        .unwrap()
        .to_owned();
    *tg.responder.lock().unwrap() = Some(Arc::new(|body| {
        let last = body["messages"].as_array()?.last()?;
        Some(
            if support::text_of(last).contains("Second question") {
                "Second selection acknowledged"
            } else if support::text_of(last).contains("Private question") {
                "DM selection acknowledged"
            } else {
                "[NO_REPLY]"
            }
            .to_owned(),
        )
    }));
    let dm_callback = |update, id: &str, sender| {
        json!({"update_id":update,
        "callback_query":{"id":id, "from":{"id":sender,"is_bot":false,"first_name":"Operator"},
            "message":{"message_id":dm_message_id,"chat":{"id":777,"type":"private"}}, "data":dm_token}})
    };
    for event in [
        dm_callback(9, "dm-forged", 55),
        dm_callback(10, "dm-click", 777),
        dm_callback(11, "dm-click", 777),
    ] {
        tg.updates.lock().unwrap().push(event);
    }
    wait_for_telegram_cursor(&state, "main", 11).await;
    let second = support::eventually(
        || async { tg.sent_deliveries.lock().unwrap().clone() },
        |v| {
            v.iter()
                .any(|(_, b)| b["chat_id"] == 777 && b["text"] == "Second question")
        },
    )
    .await;
    assert_eq!(
        second
            .iter()
            .filter(|(_, b)| b["chat_id"] == 777 && b["text"] == "Second question")
            .count(),
        1,
        "DM callback did not send exactly one next card: {second:?}"
    );
    provider_request(&tg, "Private question", true).await;
    let selections: Vec<_> = {
        let requests = tg.requests.lock().unwrap();
        requests
            .iter()
            .filter_map(|body| {
                let last = body["messages"].as_array()?.last()?;
                let text = support::text_of(last);
                (last["role"] == "user"
                    && text.contains("Private question")
                    && text.contains("yes"))
                .then_some(text)
            })
            .collect()
    };
    assert_eq!(
        selections.len(),
        1,
        "expected one DM selection turn: {selections:?}"
    );
    assert!(
        selections[0].contains("Yes") && selections[0].contains("777"),
        "missing DM choice or clicker: {}",
        selections[0]
    );
    let answers = tg.callback_answers.lock().unwrap().clone();
    for id in ["dm-forged", "dm-click"] {
        assert!(
            answers
                .iter()
                .any(|(_, body)| body["callback_query_id"] == id),
            "missing DM acknowledgement for {id}: {answers:?}"
        );
    }
    let second_token = second
        .iter()
        .find(|(_, b)| b["text"] == "Second question")
        .expect("second card was not sent")
        .1["reply_markup"]["inline_keyboard"][0][0]["callback_data"]
        .as_str()
        .unwrap();
    let second_id = support::eventually(
        || async {
            tg.sent_receipts
                .lock()
                .unwrap()
                .iter()
                .find(|(chat, _, text)| *chat == 777 && text == "Second question")
                .map(|(_, id, _)| *id)
        },
        Option::is_some,
    )
    .await
    .expect("second card receipt missing");
    tg.updates.lock().unwrap().push(json!({"update_id":12,"callback_query":{"id":"dm-second", "from":{"id":777,"is_bot":false,"first_name":"Operator"}, "message":{"message_id":second_id,"chat":{"id":777,"type":"private"}},"data":second_token}}));
    wait_for_telegram_cursor(&state, "main", 12).await;
    let replies = support::eventually(
        || async { tg.sent_messages.lock().unwrap().clone() },
        |v| {
            v.iter()
                .any(|(chat, text)| *chat == 777 && text == "Second selection acknowledged")
        },
    )
    .await;
    assert_eq!(
        replies
            .iter()
            .filter(|(chat, text)| *chat == 777 && text == "Second selection acknowledged")
            .count(),
        1,
        "second card was not reusable: {replies:?}"
    );
}
