use super::*;

fn message(role: Role, content: &str) -> Message {
    Message::new(uuid::Uuid::new_v4().to_string(), role, content.to_owned())
}

#[test]
fn links_addresses_uuids_and_long_numbers_are_cited_items() {
    let text = "Hi Maria (maria@acme.example), the doc is at https://docs.acme.example/q4?id=7, \
                see [the board](https://board.example/t/1f0e8a52-3b6c-4d1e-9f2a-0c4b5d6e7f80). \
                Task 1f0e8a52-3b6c-4d1e-9f2a-0c4b5d6e7f81, call +84901234567 or order 20261218.";
    assert_eq!(
        cited_items(text),
        [
            "https://docs.acme.example/q4?id=7",
            "https://board.example/t/1f0e8a52-3b6c-4d1e-9f2a-0c4b5d6e7f80",
            "maria@acme.example",
            "1f0e8a52-3b6c-4d1e-9f2a-0c4b5d6e7f81",
            "+84901234567",
            "20261218",
        ]
    );
    // Short numbers, plain words and repeats are not items.
    assert_eq!(
        cited_items("Meet at 10:30 on 18/12, room 402."),
        Vec::<String>::new()
    );
    assert_eq!(
        cited_items("https://a.example/x and https://a.example/x."),
        ["https://a.example/x"]
    );
}

#[test]
fn only_what_the_conversation_read_or_was_given_counts_as_a_source() {
    let history = [
        message(Role::System, "Team site: https://acme.example"),
        message(Role::User, "Email the deck to Maria@Acme.example"),
        message(Role::Assistant, "I will send it to bob@acme.example"),
        message(
            Role::Tool,
            r#"{"results":[{"url":"https://www.news.example/story?a=1&amp;b=2","phone":"+84 90 123 4567"}]}"#,
        ),
    ];
    let evidence = evidence(&history);
    for item in [
        "maria@acme.example",
        "https://acme.example/",
        "https://news.example/story?a=1&b=2",
        "http://www.news.example/story",
        "+84901234567",
    ] {
        assert!(is_supported(item, &evidence), "{item}");
    }
    // The bot's own words are not a source.
    assert!(!is_supported("bob@acme.example", &evidence));
    assert!(!is_supported(
        "https://acme.example.evil.test/login",
        &evidence
    ));
    assert_eq!(
        unsupported(
            "Deck for maria@acme.example: https://acme.example/deck, cc bob@acme.example",
            &evidence
        ),
        ["https://acme.example/deck", "bob@acme.example"]
    );
}

#[test]
fn the_hold_names_the_items_and_how_to_go_on() {
    let message = hold_message(&["bob@acme.example".to_owned()]);
    assert!(message.starts_with("Not sent yet."));
    assert!(message.contains("`bob@acme.example`"));
    assert!(message.contains("make the same call again"));
    let many: Vec<String> = (0..10).map(|i| format!("{i}0000000")).collect();
    let message = hold_message(&many);
    assert!(message.contains("`70000000`"));
    assert!(!message.contains("`80000000`"));
    assert!(message.contains("and 2 more"));
}
