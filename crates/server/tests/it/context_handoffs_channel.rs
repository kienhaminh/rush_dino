//! A real paired-channel receipt is required to use a channel-scoped source grant.
use super::*;

#[tokio::test]
async fn paired_channel_grant_is_scoped_to_the_live_seat_and_revocable() {
    let home = tempfile::tempdir().unwrap();
    let (api, state, tg, _server, _llm, _telegram) = start_env(home.path()).await;
    pair_dm(&api, &tg, "main", 1, 777).await;
    tg.updates.lock().unwrap().push(group_membership_update(
        2,
        json!({"status":"left"}),
        json!({"status":"member"}),
    ));
    wait_for_telegram_cursor(&state, "main", 2).await;
    let mut other =
        group_membership_update(3, json!({"status":"left"}), json!({"status":"member"}));
    other["my_chat_member"]["chat"]["id"] = json!(-501);
    tg.updates.lock().unwrap().push(other);
    wait_for_telegram_cursor(&state, "main", 3).await;
    let pool = state.pool();
    let target: String = sqlx::query_scalar("SELECT conversation_id FROM channels WHERE external_chat_id='-500' AND state='active' AND external_thread_id=''").fetch_one(pool.as_ref()).await.unwrap();
    let id = "c".repeat(64);
    let bytes = b"channel-specific revision 918";
    sqlx::query("INSERT INTO context_hub_sources(id,conversation_id,name,size,sha256,written,ready,updated_at) VALUES(?,'desktop','mix.txt',?,?,?,1,0)")
        .bind(&id).bind(bytes.len() as i64).bind("d".repeat(64)).bind(bytes.len() as i64).execute(pool.as_ref()).await.unwrap();
    sqlx::query("INSERT INTO context_hub_pieces(source_id,offset,bytes) VALUES(?,0,?)")
        .bind(&id)
        .bind(bytes.as_slice())
        .execute(pool.as_ref())
        .await
        .unwrap();
    let body = json!({"sourceId":id,"sourceConversation":"desktop","recipientAgent":"main","targetConversation":target});
    let (status, _) = api
        .call(
            Method::POST,
            "/api/context-hub/source-grants",
            Some(body.clone()),
        )
        .await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "channel publication requires explicit consent"
    );
    let mut body = body;
    body["publishToChannel"] = json!(true);
    let (status, grant) = api
        .call(
            Method::POST,
            "/api/context-hub/source-grants",
            Some(body.clone()),
        )
        .await;
    assert!(status.is_success(), "{status}: {grant}");
    let grant_id = grant["id"].as_str().unwrap().to_owned();
    let (status, bot) = api.call(Method::POST,"/api/agents",Some(json!({"name":"unseated","description":"not in the channel","greet":false,"create":true}))).await;
    assert!(status.is_success(), "{bot}");
    body["recipientAgent"] = json!("unseated");
    let (status, _) = api
        .call(Method::POST, "/api/context-hub/source-grants", Some(body))
        .await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "unseated bot cannot receive a channel grant"
    );
    let source_id = id.clone();
    *tg.tool_responder.lock().unwrap() = Some(Arc::new(move |request| {
        let last = request["messages"].as_array()?.last()?;
        if last["role"] == "tool" || !support::text_of(last).contains("channel-source-check") {
            return None;
        }
        Some(json!({"tool":"context_source","args":{"source_id":source_id}}))
    }));
    for (update, chat_id, marker, allowed) in [
        (4, -500, "channel-source-check-one", true),
        (5, -501, "channel-source-check-other", false),
        (6, -500, "channel-source-check-revoked", false),
    ] {
        if update == 6 {
            let (status, result) = api
                .call(
                    Method::DELETE,
                    &format!("/api/context-hub/source-grants/{grant_id}"),
                    None,
                )
                .await;
            assert!(status.is_success(), "{result}");
        }
        let mut message = group_update(
            update,
            100 + update,
            json!({"id":777,"is_bot":false,"first_name":"Operator"}),
            marker,
        );
        message["message"]["chat"]["id"] = json!(chat_id);
        message["message"]["chat"]["type"] = json!("supergroup");
        tg.updates.lock().unwrap().push(message);
        let request = provider_request(&tg, marker, true).await;
        let result = support::text_of(request["messages"].as_array().unwrap().last().unwrap());
        assert_eq!(
            result.contains("channel-specific revision 918"),
            allowed,
            "{result}"
        );
    }
}
