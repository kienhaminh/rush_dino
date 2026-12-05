use super::model::{
    EventTriggerItem, TriggerDraft, TrustLevel, cooldown_label, default_test_event,
    delivery_status_label, trust_label,
};

#[test]
fn draft_validates_required_fields_and_cooldown() {
    let mut draft = TriggerDraft::new();
    assert_eq!(draft.create_body("main"), Err("Name the trigger."));

    draft.name = "PR watcher".to_owned();
    draft.source = "   ".to_owned();
    assert_eq!(draft.create_body("main"), Err("Name the event source."));

    draft.source = "github".to_owned();
    draft.prompt_template = "".to_owned();
    assert_eq!(draft.create_body("main"), Err("Write the prompt template."));

    draft.prompt_template = "Inspect {{event}}".to_owned();
    draft.cooldown_seconds = "nope".to_owned();
    assert_eq!(
        draft.create_body("main"),
        Err("Enter cooldown as a whole number of seconds.")
    );

    draft.cooldown_seconds = "-5".to_owned();
    assert_eq!(
        draft.create_body("main"),
        Err("Cooldown cannot be negative.")
    );
}

#[test]
fn draft_serializes_create_and_update_bodies_cleanly() {
    let mut draft = TriggerDraft::new();
    draft.name = "  Sentry alerts  ".to_owned();
    draft.source = "sentry".to_owned();
    draft.event_filter = "  ".to_owned();
    draft.prompt_template = "Investigate {{event}}:\n{{payload}}".to_owned();
    draft.trust_level = TrustLevel::Operator;
    draft.cooldown_seconds = "120".to_owned();
    draft.enabled = false;

    let created = draft.create_body("coder").expect("valid create body");
    assert_eq!(created["targetBotId"], "coder");
    assert_eq!(created["name"], "Sentry alerts");
    assert_eq!(created["eventFilter"], "*");
    assert_eq!(created["trustLevel"], "operator");
    assert_eq!(created["cooldownSeconds"], 120);
    assert_eq!(created["enabled"], false);

    let updated = draft.update_body().expect("valid update body");
    assert!(updated.get("targetBotId").is_none());
    assert_eq!(updated["source"], "sentry");
}

#[test]
fn draft_roundtrips_from_existing_trigger() {
    let item = EventTriggerItem {
        id: "trig-1".to_owned(),
        name: "Deploy webhook".to_owned(),
        target_bot_id: "ops".to_owned(),
        source: "vercel".to_owned(),
        event_filter: "deployment.*".to_owned(),
        prompt_template: "Check {{event}}".to_owned(),
        trust_level: "operator".to_owned(),
        cooldown_seconds: 300,
        enabled: true,
        last_fired_at: None,
        created_at: "2026-12-03T10:00:00Z".to_owned(),
        updated_at: "2026-12-03T10:00:00Z".to_owned(),
    };
    let draft = TriggerDraft::from_trigger(&item);
    assert_eq!(draft.trust_level, TrustLevel::Operator);
    assert_eq!(draft.cooldown_seconds, "300");
    assert_eq!(draft.event_filter, "deployment.*");
}

#[test]
fn labels_and_default_test_event_match_filter_patterns() {
    assert_eq!(default_test_event("*"), "manual.test");
    assert_eq!(default_test_event("  "), "manual.test");
    assert_eq!(default_test_event("pull_request.*"), "pull_request.test");
    assert_eq!(default_test_event("push, release"), "push");

    assert_eq!(trust_label("operator"), "Operator (trusted)");
    assert_eq!(trust_label("external"), "External (untrusted)");
    assert_eq!(delivery_status_label("filtered"), "Filtered out");
    assert_eq!(delivery_status_label("dispatched"), "Dispatched");
    assert_eq!(cooldown_label(0), "No cooldown");
    assert_eq!(cooldown_label(300), "5m cooldown");
    assert_eq!(cooldown_label(3600), "1h cooldown");
}
