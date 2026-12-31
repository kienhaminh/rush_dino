use chrono::FixedOffset;

use super::*;

fn record(id: &str, kind: &str, status: &str, text: &str, updated: &str) -> DerivedRecord {
    DerivedRecord {
        id: id.to_owned(),
        scope: "global".to_owned(),
        kind: kind.to_owned(),
        text: text.to_owned(),
        status: status.to_owned(),
        created_at: "2026-11-12T09:00:00Z".to_owned(),
        updated_at: updated.to_owned(),
        ..Default::default()
    }
}

fn pin(id: &str, text: &str, superseded_by: Option<&str>) -> PinnedInstruction {
    PinnedInstruction {
        id: id.to_owned(),
        text: text.to_owned(),
        subject: "user".to_owned(),
        attribute: "workflow".to_owned(),
        created_at: "2026-11-20T10:00:00Z".to_owned(),
        updated_at: "2026-11-20T10:00:00Z".to_owned(),
        superseded_by: superseded_by.map(str::to_owned),
        delivered: true,
        ..Default::default()
    }
}

fn change(id: &str, actor: &str, action: &str, record_id: Option<&str>, at: &str) -> BrainChange {
    BrainChange {
        id: id.to_owned(),
        at: at.to_owned(),
        actor: actor.to_owned(),
        kind: "memory".to_owned(),
        action: action.to_owned(),
        operation: "add".to_owned(),
        record_id: record_id.map(str::to_owned),
        undoable: true,
        ..Default::default()
    }
}

fn now() -> chrono::DateTime<FixedOffset> {
    FixedOffset::east_opt(7 * 3600)
        .unwrap()
        .with_ymd_and_hms(2026, 11, 30, 18, 0, 0)
        .unwrap()
}

#[test]
fn decodes_server_payloads_leniently() {
    let records: RecordsResponse = serde_json::from_str(
        r#"{"records":[{"id":"r1","scope":"global","kind":"guidance","text":"Ask first",
        "status":"active","version":2,"createdAt":"2026-11-12T09:00:00Z",
        "updatedAt":"2026-11-13T09:00:00Z","evidence":["o1","o2"],"qualifiers":[],
        "somethingNew":true}]}"#,
    )
    .unwrap();
    assert_eq!(records.records[0].evidence.len(), 2);

    let pins: PinsResponse = serde_json::from_str(
        r#"{"pins":[{"id":"p1","text":"Ask before pushing","subject":"user","attribute":"git",
        "createdAt":"x","updatedAt":"x","supersededBy":null,"delivered":false}],"budgetChars":800}"#,
    )
    .unwrap();
    assert!(!pins.pins[0].delivered);
    assert_eq!(pins.pins[0].always_apply, None);
    let topical: PinnedInstruction = serde_json::from_str(r#"{"alwaysApply":false}"#).unwrap();
    assert_eq!(topical.always_apply, Some(false));

    let changes: ChangesResponse = serde_json::from_str(
        r#"{"changes":[{"id":"c1","at":"x","actor":"dreamer","kind":"pin","action":"deleted",
        "operation":"pin_delete","text":"old","pinId":"p1","undoable":true,"undoneAt":null}]}"#,
    )
    .unwrap();
    assert_eq!(changes.changes[0].pin_id.as_deref(), Some("p1"));

    let skills: SkillsResponse = serde_json::from_str(
        r#"{"items":[{"name":"handoff","description":"d","instructions":"i","path":"/p",
        "tools":["read"],"isBuiltIn":true,"enabled":true,"usedBy":[{"id":"a","name":"Ankylo"}]}]}"#,
    )
    .unwrap();
    assert!(skills.items[0].is_built_in);
    assert_eq!(skills.items[0].used_by[0].name, "Ankylo");
}

#[test]
fn record_states_follow_the_server_status() {
    assert_eq!(record_state("active"), Some(StatusFilter::InUse));
    assert_eq!(record_state("waiting"), Some(StatusFilter::InUse));
    assert_eq!(record_state("retired"), Some(StatusFilter::Retired));
    assert_eq!(record_state("superseded"), Some(StatusFilter::Retired));
    assert_eq!(record_state("dropped"), None);
    assert_eq!(record_state("proposed"), None);
}

#[test]
fn entries_join_records_and_pins_and_hide_dropped_records() {
    let records = vec![
        record("r1", "memory", "active", "Uses bun", "2026-11-13T09:00:00Z"),
        record(
            "r2",
            "guidance",
            "retired",
            "Ask first",
            "2026-11-14T09:00:00Z",
        ),
        record("r3", "memory", "dropped", "Gone", "2026-11-14T09:00:00Z"),
    ];
    let pins = vec![
        pin("p1", "Ask before pushing", None),
        pin("p0", "Old", Some("p1")),
    ];
    let changes = vec![change(
        "c1",
        "main",
        "added",
        Some("r1"),
        "2026-11-12T09:00:00Z",
    )];
    let entries = memory_entries(&records, &pins, &changes);
    let ids: Vec<&str> = entries.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids, ["r1", "r2", "p1", "p0"]);
    assert_eq!(entries[0].actor, "main");
    assert_eq!(entries[1].kind, EntryKind::Guidance);
    assert_eq!(entries[1].status, StatusFilter::Retired);
    assert_eq!(entries[2].kind, EntryKind::Pinned);
    assert_eq!(entries[3].status, StatusFilter::Retired);
    assert_eq!(entries[2].scope, "general");
}

#[test]
fn filter_by_kind_status_actor_scope_and_query() {
    let mut project = record(
        "r4",
        "memory",
        "active",
        "Tests run with bun",
        "2026-11-15T09:00:00Z",
    );
    project.scope = "space:rushdino".to_owned();
    let records = vec![
        record(
            "r1",
            "memory",
            "active",
            "Uses bun not npm",
            "2026-11-13T09:00:00Z",
        ),
        record(
            "r2",
            "guidance",
            "active",
            "Ask first",
            "2026-11-14T09:00:00Z",
        ),
        project,
    ];
    let pins = vec![pin("p1", "Ask before pushing", None)];
    let changes = vec![change(
        "c1",
        "main",
        "added",
        Some("r2"),
        "2026-11-12T09:00:00Z",
    )];
    let entries = memory_entries(&records, &pins, &changes);

    let ids = |filter: &MemoryFilter| -> Vec<String> {
        filter_entries(&entries, filter)
            .into_iter()
            .map(|e| e.id.clone())
            .collect()
    };
    let all = MemoryFilter::default();
    assert_eq!(
        ids(&all),
        ["p1", "r4", "r2", "r1"],
        "newest first by default"
    );
    assert_eq!(
        ids(&MemoryFilter {
            kind: KindFilter::Pinned,
            ..all.clone()
        }),
        ["p1"]
    );
    assert_eq!(
        ids(&MemoryFilter {
            actor: Some("main".to_owned()),
            ..all.clone()
        }),
        ["r2"]
    );
    assert_eq!(
        ids(&MemoryFilter {
            scope: Some("space:rushdino".to_owned()),
            ..all.clone()
        }),
        ["r4"]
    );
    assert_eq!(
        ids(&MemoryFilter {
            query: "  BUN tests ".to_owned(),
            ..all.clone()
        }),
        ["r4"]
    );
    assert!(
        ids(&MemoryFilter {
            status: StatusFilter::Retired,
            ..all
        })
        .is_empty()
    );
}

#[test]
fn scopes_count_shown_entries_general_first() {
    let mut project = record("r4", "memory", "active", "x", "2026-11-15T09:00:00Z");
    project.scope = "space:rushdino".to_owned();
    let records = vec![
        record("r1", "memory", "active", "a", "2026-11-13T09:00:00Z"),
        record("r2", "memory", "retired", "b", "2026-11-13T09:00:00Z"),
        project,
    ];
    let entries = memory_entries(&records, &[pin("p1", "c", None)], &[]);
    let scopes = scope_counts(&entries, StatusFilter::InUse, &ScopeNames::default());
    let shown: Vec<(Option<&str>, &str, usize)> = scopes
        .iter()
        .map(|s| (s.key.as_deref(), s.label.as_str(), s.count))
        .collect();
    assert_eq!(
        shown,
        [
            (None, "All", 3),
            (Some("general"), "General", 2),
            (Some("space:rushdino"), "rushdino", 1)
        ]
    );
    let groups = group_by_scope(
        filter_entries(&entries, &MemoryFilter::default()),
        &ScopeNames::default(),
    );
    let keys: Vec<&str> = groups.iter().map(|(key, _)| key.as_str()).collect();
    assert_eq!(keys, ["general", "space:rushdino"]);
}

// Failure cases: a project or bot shows its raw id although its name is known, an unknown
// project loses its id label, or scopes sort by id instead of the name on screen.
#[test]
fn scopes_read_and_sort_by_project_and_bot_names() {
    let scoped = |id: &str, scope: &str| {
        let mut r = record(id, "memory", "active", id, "2026-11-15T09:00:00Z");
        r.memory_scope = scope.to_owned();
        r
    };
    let records = vec![
        scoped("r1", "space:p-1"),
        scoped("r2", "bot:ankylo"),
        scoped("r3", "space:p-gone"),
        scoped("r4", "general"),
    ];
    let names = ScopeNames::new(
        [("p-1".to_owned(), "Zebra app".to_owned())],
        [("ankylo".to_owned(), "Ankylo".to_owned())],
    );
    assert_eq!(names.label("space:p-1"), "Zebra app");
    assert_eq!(names.label("bot:ankylo"), "Ankylo");
    assert_eq!(names.label("space:p-gone"), "p-gone");
    assert_eq!(names.label("global"), "General");
    let entries = memory_entries(&records, &[], &[]);
    let labels: Vec<String> = scope_counts(&entries, StatusFilter::InUse, &names)
        .into_iter()
        .map(|s| s.label)
        .collect();
    assert_eq!(labels, ["All", "General", "Ankylo", "p-gone", "Zebra app"]);
    let groups: Vec<String> =
        group_by_scope(filter_entries(&entries, &MemoryFilter::default()), &names)
            .into_iter()
            .map(|(key, _)| names.label(&key))
            .collect();
    assert_eq!(groups, ["General", "Ankylo", "p-gone", "Zebra app"]);
}

// Failure cases: a General item does not reach every bot, a project item claims bots the
// desktop cannot know, a bot's own item reaches the team, or a Guidance target is not a bot.
#[test]
fn who_can_use_it_follows_scope_and_target() {
    let names = ScopeNames::new(
        [("p-1".to_owned(), "RushDino".to_owned())],
        [
            ("main".to_owned(), "Dino".to_owned()),
            ("ankylo".to_owned(), "Ankylo".to_owned()),
        ],
    );
    let bots = ["main".to_owned(), "ankylo".to_owned()];
    let general = scope_audience("general", &names, &bots);
    assert_eq!(general.bots, ["main", "ankylo"]);
    assert_eq!(general.label, "Whole team");
    let project = scope_audience("space:p-1", &names, &bots);
    assert!(project.bots.is_empty());
    assert_eq!(project.label, "Work in RushDino");
    let own = scope_audience("bot:ankylo", &names, &bots);
    assert_eq!(own.bots, ["ankylo"]);
    assert_eq!(own.label, "Ankylo only");

    assert_eq!(target_bot("main").as_deref(), Some("main"));
    assert_eq!(target_bot("agent:ankylo").as_deref(), Some("ankylo"));
    assert_eq!(target_bot("team"), None);
    assert_eq!(target_bot("skill:deploy"), None);
}

#[test]
fn personal_pins_appear_under_the_addressed_bot_and_legacy_pins_under_general() {
    let own: PinnedInstruction = serde_json::from_value(serde_json::json!({
        "id": "owned", "scopeOwner": "writer", "sourceBotId": "writer", "sourceMessageId": "m1"
    }))
    .unwrap();
    let old: PinnedInstruction = serde_json::from_value(serde_json::json!({
        "id": "legacy", "sourceMessageId": "m0"
    }))
    .unwrap();
    let entries = memory_entries(&[], &[own, old], &[]);
    assert_eq!(entries[0].scope, "bot:writer");
    assert_eq!(entries[0].actor, "writer");
    assert_eq!(entries[1].scope, "general");
}

// Failure cases: backticks show in a row, an unclosed backtick swallows the rest of the text,
// or punctuation after a code span wraps onto its own line.
#[test]
fn backtick_spans_become_inline_code() {
    let text = "Use `bun`, not npm; run `bun run --cwd web test`.";
    assert_eq!(
        plain_text(text),
        "Use bun, not npm; run bun run --cwd web test."
    );
    assert_eq!(
        inline_code(text),
        [
            TextSpan::text("Use "),
            TextSpan::code("bun"),
            TextSpan::text(", not npm; run "),
            TextSpan::code("bun run --cwd web test"),
            TextSpan::text("."),
        ]
    );
    assert_eq!(inline_code("a `b"), [TextSpan::text("a `b")]);
    assert_eq!(plain_text("a `b"), "a `b");
    assert_eq!(inline_code("``"), [TextSpan::text("``")]);

    let words = quote_words("Use `bun`, not `npm test`.");
    assert_eq!(
        words,
        [
            vec![TextSpan::text("Use")],
            vec![TextSpan::code("bun"), TextSpan::text(",")],
            vec![TextSpan::text("not")],
            vec![TextSpan::code("npm test"), TextSpan::text(".")],
        ]
    );
}

// Failure case: a change the server records reads as a raw operation name, or a pin Main made
// from the user's words reads like the Dreamer's.
#[test]
fn trail_phrases_follow_the_operation() {
    let op = |operation: &str, action: &str, actor: &str| {
        let mut c = change("c", actor, action, Some("r1"), "2026-11-14T09:00:00Z");
        c.operation = operation.to_owned();
        change_phrase(&c)
    };
    assert_eq!(op("add", "added", "dreamer"), "added it");
    assert_eq!(
        op("split", "added", "dreamer"),
        "split it from a broader memory"
    );
    assert_eq!(
        op("merge", "edited", "dreamer"),
        "merged older memories into it"
    );
    assert_eq!(op("rephrase", "edited", "dreamer"), "reworded it");
    assert_eq!(op("pin_rephrase", "edited", "dreamer"), "reworded it");
    assert_eq!(op("retire", "retired", "dreamer"), "retired it");
    assert_eq!(op("pin_retire", "retired", "dreamer"), "retired it");
    assert_eq!(op("return", "edited", "dreamer"), "brought it back");
    assert_eq!(
        op("reclassify", "edited", "dreamer"),
        "moved it between short- and long-term"
    );
    assert_eq!(op("delete", "deleted", "dreamer"), "deleted it");
    assert_eq!(op("pin_delete", "deleted", "dreamer"), "deleted it");
    assert_eq!(op("pin_add", "added", "main"), "pinned your words");
    assert_eq!(op("pin_add", "added", "operator"), "pinned it");
    assert_eq!(op("something_new", "edited", "dreamer"), "edited it");

    let mut reworded = change("c", "dreamer", "edited", Some("r1"), "2026-11-14T09:00:00Z");
    reworded.operation = "rephrase".to_owned();
    reworded.previous_text = Some("The web app uses npm.".to_owned());
    assert_eq!(change_was(&reworded), Some("The web app uses npm."));
    reworded.operation = "merge".to_owned();
    assert_eq!(change_was(&reworded), None);
}

// Failure cases: a row does not say who learned it, counts "1 observations", claims
// observations a note never had, or a pin loses "your own words".
#[test]
fn rows_say_where_they_came_from() {
    let mut guidance = record(
        "r1",
        "guidance",
        "active",
        "When x, y",
        "2026-11-14T09:00:00Z",
    );
    guidance.evidence = vec!["o1".to_owned(), "o2".to_owned()];
    let mut memory = record("r2", "memory", "active", "Facts", "2026-11-14T09:00:00Z");
    memory.evidence = vec!["o1".to_owned()];
    let note = record("r3", "memory", "active", "Note", "2026-11-14T09:00:00Z");
    let by_main = change("c1", "main", "added", Some("r3"), "2026-11-14T09:00:00Z");
    let entries = memory_entries(
        &[guidance, memory, note],
        &[pin("p1", "Ask", None)],
        &[by_main],
    );
    let origins: Vec<String> = entries.iter().map(entry_origin).collect();
    assert_eq!(
        origins,
        [
            "Learned by Dreamer from 2 observations",
            "Learned by Dreamer from 1 observation",
            "Noted by Dino",
            "From your own words",
        ]
    );
}

// Failure cases: the button claims a filter that History ignores, or hides one in force.
#[test]
fn the_filter_names_only_what_narrows_the_tab() {
    let names = ScopeNames::default();
    let mut filter = MemoryFilter::default();
    assert!(filter.parts(BrainTab::Memory, &names).is_empty());
    filter.scope = Some("general".to_owned());
    filter.kind = KindFilter::Guidance;
    filter.actor = Some("main".to_owned());
    filter.status = StatusFilter::Retired;
    assert_eq!(
        filter.parts(BrainTab::Memory, &names),
        ["General", "Guidance", "Dino", "Retired"]
    );
    assert_eq!(
        filter.parts(BrainTab::History, &names),
        ["Guidance", "Dino"]
    );
}

// Failure cases: a day shows twice, days or times run oldest first, or a day is taken in the
// server's zone (17:30 UTC is already tomorrow at +07:00).
#[test]
fn history_groups_changes_by_local_day() {
    let at = |id: &str, at: &str| change(id, "dreamer", "edited", None, at);
    let changes = [
        at("old", "2026-11-12T09:00:00Z"),
        at("early", "2026-11-29T17:30:00Z"),
        at("late", "2026-11-30T09:00:00Z"),
        at("yesterday", "2026-11-29T09:00:00Z"),
    ];
    let days: Vec<(String, Vec<&str>)> = group_by_day(changes.iter().collect(), &now())
        .into_iter()
        .map(|(day, items)| (day, items.iter().map(|c| c.id.as_str()).collect()))
        .collect();
    assert_eq!(
        days,
        [
            ("Today".to_owned(), vec!["late", "early"]),
            ("Yesterday".to_owned(), vec!["yesterday"]),
            ("12 Nov".to_owned(), vec!["old"]),
        ]
    );
    assert_eq!(format_clock("2026-11-29T17:30:00Z", &now()), "00:30");
}

// Failure cases: Esc leaves search before closing the inspector, or hides a search that still
// holds a query.
#[test]
fn escape_closes_inspector_then_clears_and_hides_search() {
    assert_eq!(
        escape_step(true, true, "bun"),
        Some(EscapeStep::CloseInspector)
    );
    assert_eq!(
        escape_step(false, true, "bun"),
        Some(EscapeStep::ClearSearch)
    );
    assert_eq!(escape_step(false, true, ""), Some(EscapeStep::HideSearch));
    assert_eq!(escape_step(false, false, ""), None);
}

#[test]
fn history_is_oldest_first_and_covers_pins() {
    let mut pin_change = change("c3", "dreamer", "edited", None, "2026-11-21T09:00:00Z");
    pin_change.kind = "pin".to_owned();
    pin_change.pin_id = Some("p1".to_owned());
    let mut pin_add = change("p1", "main", "added", None, "2026-11-20T10:00:00Z");
    pin_add.kind = "pin".to_owned();
    pin_add.undoable = false;
    let changes = vec![
        pin_change,
        change(
            "c2",
            "dreamer",
            "edited",
            Some("r1"),
            "2026-11-14T09:00:00Z",
        ),
        change("c1", "main", "added", Some("r1"), "2026-11-12T09:00:00Z"),
        pin_add,
    ];
    let ids = |id: &str| -> Vec<String> {
        entry_history(id, &changes)
            .into_iter()
            .map(|c| c.id.clone())
            .collect()
    };
    assert_eq!(ids("r1"), ["c1", "c2"]);
    assert_eq!(ids("p1"), ["p1", "c3"]);
    assert_eq!(learned_by("r1", &changes), "main");
    assert_eq!(learned_by("unknown", &changes), "dreamer");
}

#[test]
fn undo_is_offered_only_while_the_server_allows_it() {
    let mut c = change(
        "c1",
        "dreamer",
        "edited",
        Some("r1"),
        "2026-11-14T09:00:00Z",
    );
    assert!(can_undo(&c, None));
    assert!(!can_undo(&c, Some(&UndoState::Pending)));
    assert!(!can_undo(&c, Some(&UndoState::Done)));
    assert!(can_undo(&c, Some(&UndoState::Failed("x".to_owned()))));
    c.undone_at = Some("2026-11-15T09:00:00Z".to_owned());
    assert!(!can_undo(&c, None));
    c.undone_at = None;
    c.undoable = false;
    assert!(!can_undo(&c, None));
}

#[test]
fn undo_errors_read_as_sentences() {
    assert_eq!(
        undo_error(Some(409), "change already undone"),
        "Can't undo this: change already undone"
    );
    assert_eq!(undo_error(Some(500), "boom"), "Couldn't undo: boom");
    assert_eq!(
        undo_error(Some(409), "Server returned HTTP 409"),
        "Can't undo this: it changed since, or it can no longer be undone."
    );
    assert_eq!(
        undo_error(Some(500), "Server returned HTTP 500"),
        "Couldn't undo. The server returned an error (HTTP 500)."
    );
    assert_eq!(undo_error(None, ""), "Couldn't undo. Try again.");
}

#[test]
fn times_read_as_clock_today_and_day_otherwise() {
    let now = now();
    assert_eq!(format_when("2026-11-30T09:42:00Z", &now), "16:42");
    assert_eq!(format_when("2026-11-12T09:42:00Z", &now), "12 Nov");
    assert_eq!(format_when("2025-11-12T09:42:00Z", &now), "12 Nov 2025");
    assert_eq!(format_when("not a date", &now), "not a date");
    assert_eq!(format_day("2026-11-30T09:42:00Z", &now), "Today");
}

#[test]
fn recent_change_shows_only_todays_last_change() {
    let changes = vec![
        change("c1", "main", "added", Some("r1"), "2026-11-12T09:00:00Z"),
        change(
            "c2",
            "dreamer",
            "edited",
            Some("r1"),
            "2026-11-30T03:10:00Z",
        ),
    ];
    assert_eq!(
        recent_change("r1", &changes, &now()),
        Some(RecentChange {
            action: "Edited",
            time: "10:10".to_owned()
        })
    );
    assert_eq!(recent_change("r2", &changes, &now()), None);
}

#[test]
fn changes_filter_by_kind_and_query() {
    let mut pin_change = change("c3", "dreamer", "deleted", None, "2026-11-21T09:00:00Z");
    pin_change.kind = "pin".to_owned();
    pin_change.text = Some("Ask before pushing".to_owned());
    let mut guidance = change("c2", "dreamer", "added", Some("r2"), "2026-11-14T09:00:00Z");
    guidance.kind = "guidance".to_owned();
    guidance.text = Some("When tests fail, say so".to_owned());
    let by_main = change("c1", "main", "added", Some("r3"), "2026-11-10T09:00:00Z");
    let changes = vec![pin_change, guidance, by_main];
    let ids = |kind: KindFilter, actor: Option<&str>, query: &str| -> Vec<String> {
        filter_changes(&changes, kind, actor, query)
            .into_iter()
            .map(|c| c.id.clone())
            .collect()
    };
    assert_eq!(ids(KindFilter::All, None, ""), ["c3", "c2", "c1"]);
    assert_eq!(ids(KindFilter::Pinned, None, ""), ["c3"]);
    assert_eq!(ids(KindFilter::All, None, "tests"), ["c2"]);
    assert_eq!(ids(KindFilter::All, Some("main"), ""), ["c1"]);
    assert_eq!(ids(KindFilter::All, Some("dreamer"), "tests"), ["c2"]);
}

#[test]
fn skills_split_yours_and_built_in_by_name() {
    let skill = |name: &str, built_in: bool| SkillRecord {
        name: name.to_owned(),
        description: format!("{name} skill"),
        is_built_in: built_in,
        ..Default::default()
    };
    let skills = vec![
        skill("zeta", false),
        skill("handoff", true),
        skill("alpha", false),
    ];
    let (yours, built_in) = group_skills(&skills, "");
    assert_eq!(
        yours.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
        ["alpha", "zeta"]
    );
    assert_eq!(built_in.len(), 1);
    let (yours, built_in) = group_skills(&skills, "hand");
    assert!(yours.is_empty());
    assert_eq!(built_in.len(), 1);
}

// Failure case: a conflict is headed by the raw key the server stores.
#[test]
fn a_server_key_reads_as_a_heading() {
    assert_eq!(sentence_case(" package_manager "), "Package manager");
    assert_eq!(sentence_case("ngôn ngữ"), "Ngôn ngữ");
    assert_eq!(sentence_case(""), "");
}

#[test]
fn path_segments_are_escaped() {
    assert_eq!(path_segment("c-1_A"), "c-1_A");
    assert_eq!(path_segment("a/b c"), "a%2Fb%20c");
}

#[test]
fn a_stale_load_is_dropped() {
    let mut data = BrainData::default();
    assert!(data.needs_load());
    let first = data.begin_load();
    let second = data.begin_load();
    assert!(!data.needs_load());
    assert!(!data.is_current(first));
    assert!(data.is_current(second));
    assert!(data.records.is_loading());
}

#[test]
fn a_reload_keeps_ready_data_on_screen() {
    let mut data = BrainData {
        records: BrainLoad::Ready(vec![record("r1", "memory", "active", "a", "x")]),
        ..Default::default()
    };
    data.begin_load();
    assert!(data.records.ready().is_some());
    assert!(data.pins.is_loading());
}

#[test]
fn staged_memory_helpers_format_cleanly() {
    let mut staged = record(
        "r-staged",
        "memory",
        "staged",
        "Use bun test",
        "2026-12-03T10:00:00Z",
    );
    staged.scope = "agent:coder".to_owned();
    assert_eq!(record_state(&staged.status), Some(StatusFilter::InUse));
    let entries = memory_entries(std::slice::from_ref(&staged), &[], &[]);
    assert_eq!(entries.len(), 1);
    assert!(entries[0].staged);
    assert_eq!(record_scope_key(&staged), "agent:coder");
    assert_eq!(scope_display("main", "Rex"), "Rex");
    assert_eq!(scope_display("agent:coder", "Rex"), "Bot: coder");
    assert_eq!(
        scope_display("skill:code-review", "Rex"),
        "Skill: code-review"
    );
}
