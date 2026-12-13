use super::*;

fn button(text: &str, value: Option<&str>, url: Option<&str>) -> Button {
    Button {
        text: text.to_owned(),
        value: value.map(str::to_owned),
        url: url.map(str::to_owned),
    }
}

#[test]
fn keyboards_reject_ambiguous_actions_and_preserve_rows() {
    let choice = button("Buổi sáng", Some("sáng"), None);
    for invalid in [
        vec![],
        vec![vec![]],
        vec![vec![choice.clone(); 9]],
        vec![vec![choice.clone(); 8]; 13],
        vec![vec![button(
            "Yes",
            Some("yes"),
            Some("https://example.com"),
        )]],
        vec![vec![button("Yes", None, None)]],
        vec![vec![button("  ", Some("yes"), None)]],
        vec![vec![button("Yes", Some("  "), None)]],
        vec![vec![button("Link", None, Some("javascript:void(0)"))]],
        vec![vec![button(
            "Link",
            None,
            Some("https://alice:secret@example.com"),
        )]],
    ] {
        assert!(Card::new(invalid, "When?").is_err());
    }
    let link = button("Lịch", None, Some("https://example.org/calendar"));
    let card = Card::new(vec![vec![choice.clone(), link], vec![choice]], "Khi nào?").unwrap();
    let keyboard = &card.markup["inline_keyboard"];
    assert_eq!(
        keyboard[0][1],
        json!({"text":"Lịch","url":"https://example.org/calendar"})
    );
    let tokens = [&keyboard[0][0], &keyboard[1][0]].map(|b| b["callback_data"].as_str().unwrap());
    assert_ne!(tokens[0], tokens[1]);
    for token in tokens {
        assert!(token.len() <= 64);
        assert!(!token.contains("sáng"));
        assert_eq!(card.choices[token], ("Buổi sáng".into(), "sáng".into()));
    }
}

#[tokio::test]
async fn delivered_choices_are_bound_to_one_message_in_one_topic_and_account() {
    let dir = tempfile::tempdir().unwrap();
    let pool = rushdino_common::test_db::file_pool(&dir.path().join("cards.db"))
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO bots(id,slug) VALUES ('00000000-0000-4000-8000-000000000018','card-owner')",
    )
    .execute(&pool)
    .await
    .unwrap();
    let card = Card::new(vec![vec![button("A", Some("first"), None)]], "Choose").unwrap();
    let token = card.markup["inline_keyboard"][0][0]["callback_data"]
        .as_str()
        .unwrap();
    let mut tx = pool.begin().await.unwrap();
    card.store(
        &mut tx,
        "00000000-0000-4000-8000-000000000018",
        12,
        -78,
        "4",
        None,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert!(resolve(
        &pool,
        "00000000-0000-4000-8000-000000000018",
        12,
        -78,
        "4",
        155,
        token
    )
    .await
    .unwrap()
    .is_none());
    let mut tx = pool.begin().await.unwrap();
    bind(&mut tx, &card.id, "155").await.unwrap();
    assert!(bind(&mut tx, &card.id, "156").await.is_err());
    tx.commit().await.unwrap();
    for (bot, account, chat, thread, message, data) in [
        ("other", 12, -78, "4", 155, token),
        (
            "00000000-0000-4000-8000-000000000018",
            13,
            -78,
            "4",
            155,
            token,
        ),
        (
            "00000000-0000-4000-8000-000000000018",
            12,
            -79,
            "4",
            155,
            token,
        ),
        (
            "00000000-0000-4000-8000-000000000018",
            12,
            -78,
            "5",
            155,
            token,
        ),
        (
            "00000000-0000-4000-8000-000000000018",
            12,
            -78,
            "",
            155,
            token,
        ),
        (
            "00000000-0000-4000-8000-000000000018",
            12,
            -78,
            "4",
            156,
            token,
        ),
        (
            "00000000-0000-4000-8000-000000000018",
            12,
            -78,
            "4",
            155,
            "first",
        ),
    ] {
        assert!(resolve(&pool, bot, account, chat, thread, message, data)
            .await
            .unwrap()
            .is_none());
    }
    let selection = resolve(
        &pool,
        "00000000-0000-4000-8000-000000000018",
        12,
        -78,
        "4",
        155,
        token,
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(
        (
            selection.prompt.as_str(),
            selection.label.as_str(),
            selection.value.as_str()
        ),
        ("Choose", "A", "first")
    );
}
