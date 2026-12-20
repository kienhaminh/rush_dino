use super::*;

fn now() -> DateTime<Utc> {
    DateTime::parse_from_rfc3339("2026-12-20T05:30:00Z")
        .unwrap()
        .with_timezone(&Utc)
}

#[test]
fn the_query_names_the_bot_and_where_the_period_starts() {
    assert_eq!(export_query(None, Period::All, now()), "");
    assert_eq!(
        export_query(None, Period::Week, now()),
        "?since=2026-12-13T05%3A30%3A00Z"
    );
    assert_eq!(
        export_query(Some("6f1c2a4e-0b7d"), Period::Quarter, now()),
        "?bot=6f1c2a4e-0b7d&since=2026-09-21T05%3A30%3A00Z"
    );
    assert_eq!(
        export_query(Some("a b&c"), Period::All, now()),
        "?bot=a+b%26c"
    );
}

#[test]
fn the_result_reads_as_a_sentence() {
    assert_eq!(
        default_file_name(NaiveDate::from_ymd_opt(2026, 12, 20).unwrap()),
        "rushdino-chats-2026-12-20.jsonl"
    );
    assert_eq!(saved_line(1, Some("a.jsonl")), "Saved 1 chat to a.jsonl.");
    assert_eq!(
        saved_line(1_204, Some("rushdino-chats-2026-12-20.jsonl")),
        "Saved 1204 chats to rushdino-chats-2026-12-20.jsonl."
    );
    assert_eq!(
        saved_line(0, None),
        "No chats matched, so no file was saved."
    );
}

#[test]
fn a_new_export_covers_30_days_and_only_saving_is_busy() {
    let mut export = ExportChats {
        phase: Phase::Choosing {
            error: Some("Server unreachable".into()),
        },
        ..ExportChats::default()
    };
    assert_eq!(export.period, Period::Month);
    assert!(export.idle() && !export.saving());
    // While the save panel is open, nothing else starts and the dialog can still close.
    export.phase = Phase::Picking;
    assert!(!export.idle() && !export.saving());
    export.phase = Phase::Saving(Arc::new(AtomicU64::new(0)));
    assert!(!export.idle() && export.saving());
}
