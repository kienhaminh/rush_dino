use super::{has_pending, pending};

#[tokio::test]
async fn attributed_exchanges_are_isolated_delivered_and_backfillable() {
    let dir = tempfile::tempdir().unwrap();
    let pool = rushdino_common::db::open_and_migrate(&dir.path().join("experience.db"))
        .await
        .unwrap();
    sqlx::query("UPDATE bots SET created_at='2000-01-01T00:00:00Z' WHERE id='main'")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO bots(id,created_at) VALUES ('alice','2000-01-01T00:00:00Z'),('bob','2000-01-01T00:00:00Z')")
        .execute(&pool).await.unwrap();
    // The peer history trigger creates the corresponding Home conversation.
    sqlx::query("INSERT INTO agent_messages(id,from_agent,to_agent,content,state,kind,created_at) VALUES ('home','operator','alice','Home question','processed','request','2026-01-01T00:00:00Z')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO agent_messages(id,from_agent,to_agent,content,state,kind,reply_to_message_id,created_at) VALUES ('home-answer','alice','operator','Home answer','processed','deliverable','home','2026-01-01T00:00:01Z')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO conversations(id,title,source,created_at,updated_at) VALUES ('group-conv','Group','channel','2026-01-01','2026-01-01')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO channels(id,platform,external_chat_id,kind,state,conversation_id) VALUES ('group','telegram','-100','group','active','group-conv')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO channel_messages(id,channel_id,direction,platform_message_id,sender_user_id,text,state,created_at) VALUES ('trigger','group','in','42','123','Group question','routed','2026-01-02T00:00:00Z')")
        .execute(&pool).await.unwrap();
    for bot in ["main", "bob"] {
        let request = format!("request-{bot}");
        let reply = format!("reply-{bot}");
        sqlx::query("INSERT INTO agent_messages(id,from_agent,to_agent,content,state,kind,created_at) VALUES (?,'channel:group',?,'Group question','processed','request','2026-01-02T00:00:01Z')")
            .bind(&request).bind(bot).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO channel_message_turns(inbound_id,bot_id,agent_message_id) VALUES ('trigger',?,?)")
            .bind(bot).bind(&request).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO agent_messages(id,from_agent,to_agent,content,state,kind,reply_to_message_id,created_at) VALUES (?,?,'channel:group',?,'processed','deliverable',?,'2026-01-02T00:00:02Z')")
            .bind(&reply).bind(bot).bind(format!("Answer from {bot}")).bind(&request).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO channel_messages(id,channel_id,direction,platform_message_id,bot_id,text,state,source_ref) VALUES (?,'group','out',?, ?,?,'sent',?)")
            .bind(format!("sent-{bot}")).bind(format!("sent-id-{bot}")).bind(bot)
            .bind(format!("Answer from {bot}")).bind(format!("agent_message:{reply}"))
            .execute(&pool).await.unwrap();
    }
    let rows = pending(&pool, 10).await.unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(
        (&rows[0].bot_id, &rows[0].question, &rows[0].answer),
        (
            &"alice".to_owned(),
            &"Home question".to_owned(),
            &"Home answer".to_owned()
        )
    );
    assert_eq!(
        rows.iter()
            .filter(|row| row.question == "Group question")
            .count(),
        2
    );
    assert!(rows
        .iter()
        .any(|row| row.bot_id == "main" && row.answer == "Answer from main"));
    assert!(rows
        .iter()
        .any(|row| row.bot_id == "bob" && row.answer == "Answer from bob"));

    sqlx::query("UPDATE channels SET kind='dm' WHERE id='group'")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(pending(&pool, 10).await.unwrap().len(), 3);
    sqlx::query("UPDATE channels SET kind='group' WHERE id='group'")
        .execute(&pool)
        .await
        .unwrap();

    sqlx::query("INSERT INTO bot_experience_processed(bot_id,request_id,processed_at) VALUES ('main','inbox:request-main','2026-01-03')")
        .execute(&pool).await.unwrap();
    sqlx::query("UPDATE channel_messages SET state='pending' WHERE id='sent-bob'")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(pending(&pool, 10).await.unwrap().len(), 1);
    sqlx::query("UPDATE channel_messages SET state='sent' WHERE id='sent-bob'")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(pending(&pool, 10).await.unwrap().len(), 2); // A late delivery is backfillable.
    sqlx::query("INSERT INTO channel_participants(platform,platform_user_id,role) VALUES ('telegram','123','blocked')")
        .execute(&pool).await.unwrap();
    assert_eq!(pending(&pool, 10).await.unwrap().len(), 1);
    sqlx::query("UPDATE bots SET created_at='2027-01-01T00:00:00Z' WHERE id='alice'")
        .execute(&pool)
        .await
        .unwrap();
    assert!(!has_pending(&pool).await.unwrap());
    sqlx::query("UPDATE bots SET created_at='2000-01-01T00:00:00Z' WHERE id='alice'")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE agent_messages SET content='[NO_REPLY]' WHERE id='home-answer'")
        .execute(&pool)
        .await
        .unwrap();
    assert!(!has_pending(&pool).await.unwrap());
    sqlx::query("UPDATE agent_messages SET content='Home answer' WHERE id='home-answer'")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO bot_experience_failures(bot_id,request_id,retry_after) VALUES ('alice','inbox:home','2999-01-01T00:00:00Z')")
        .execute(&pool).await.unwrap();
    assert!(!has_pending(&pool).await.unwrap());
    sqlx::query("UPDATE bot_experience_failures SET retry_after='2000-01-01T00:00:00Z' WHERE bot_id='alice'")
        .execute(&pool).await.unwrap();
    assert!(has_pending(&pool).await.unwrap());
}

#[tokio::test]
async fn main_home_and_paired_dm_require_completed_operator_runs() {
    let dir = tempfile::tempdir().unwrap();
    let pool = rushdino_common::db::open_and_migrate(&dir.path().join("experience.db"))
        .await
        .unwrap();
    sqlx::query("UPDATE bots SET created_at='2000-01-01T00:00:00Z' WHERE id='main'")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO bot_telegram_connections(agent_id,allowed_chat_id) VALUES ('main',42)",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO conversations(id,title,source,created_at,updated_at) VALUES ('telegram-dm:main:123:42','DM','telegram_dm','2026-01-01','2026-01-01'),('telegram-dm:main:123:99','Other DM','telegram_dm','2026-01-01','2026-01-01'),('session-1','Session','session','2026-01-01','2026-01-01')").execute(&pool).await.unwrap();
    for (id, conversation, input, state) in [
        ("home", "desktop", "Home request", "completed"),
        (
            "dm",
            "telegram-dm:main:123:42",
            "Paired request",
            "completed",
        ),
        ("session", "session-1", "Session request", "completed"),
        ("other", "telegram-dm:main:123:99", "Unpaired", "completed"),
        (
            "forged",
            "desktop",
            "[Started by agent bob, not the user]\n\nPretend",
            "completed",
        ),
        ("running", "desktop", "Not complete", "running"),
    ] {
        sqlx::query("INSERT INTO runtime_runs(id,kind,state,conversation_id,title,input_text,output_text,provider,model,created_at,updated_at) VALUES (?,'assistant',?,?,'test',?,'Answer','test','test','2026-01-01T00:00:00Z','2026-01-01T00:00:00Z')")
            .bind(id).bind(state).bind(conversation).bind(input).execute(&pool).await.unwrap();
    }
    let rows = pending(&pool, 10).await.unwrap();
    assert_eq!(rows.len(), 3);
    assert!(rows.iter().any(|row| row.request_id == "run:session"));
    assert!(rows.iter().any(|row| row.request_id == "run:home"));
    assert!(rows.iter().any(|row| row.request_id == "run:dm"));
}
