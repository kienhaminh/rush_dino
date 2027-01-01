use super::*;

fn server(key: &str, kind: ServerKind) -> TransferServer {
    TransferServer {
        key: key.to_owned(),
        name: key.to_owned(),
        kind,
        profile_id: Some(key.to_owned()),
    }
}

fn moving(source: &str, target: &str, hand_over: bool, merge: bool) -> MoveData {
    MoveData {
        servers: vec![
            server(source, ServerKind::Local),
            server(target, ServerKind::Remote),
        ],
        from: 0,
        to: 1,
        hand_over,
        merge,
        skip_traces: false,
        leave_secrets: false,
        opened: HashMap::new(),
        background: false,
        show_details: false,
        phase: Phase::Choosing,
    }
}

#[test]
fn default_pair_selects_local_to_connected_remote_or_fallback_pair() {
    let servers = [
        server("local", ServerKind::Local),
        server("railway", ServerKind::Remote),
        server("vps", ServerKind::Remote),
    ];
    assert_eq!(default_pair(&servers, Some(0)), (0, 1));
    assert_eq!(default_pair(&servers, Some(1)), (0, 1));
    assert_eq!(default_pair(&servers, Some(2)), (0, 2));
    assert_eq!(default_pair(&servers[1..], Some(1)), (1, 0));
    assert_eq!(default_pair(&servers, None), (0, 1));
}

#[test]
fn summary_line_formats_nonzero_manifest_counts_and_size() {
    let manifest = Manifest {
        counts: [
            ("bots".to_owned(), 3),
            ("conversations".to_owned(), 1),
            ("messages".to_owned(), 4000),
            ("memory".to_owned(), 12_345),
            ("tasks".to_owned(), 0),
            ("spaces".to_owned(), 2),
        ]
        .into(),
        ..Manifest::default()
    };
    assert_eq!(
        summary_line(&manifest, 5 * 1024 * 1024),
        "3 bots, 1 chat, 12,345 Memory records, 2 Spaces, 5.0 MB"
    );
    assert_eq!(summary_line(&Manifest::default(), 0), "");
}

#[test]
fn bytes_detail_formats_transfer_progress_when_total_nonzero() {
    let moving = Progress {
        step: Step::Sending,
        done: 1024 * 1024,
        total: 4 * 1024 * 1024,
    };
    assert_eq!(bytes_detail(&moving).as_deref(), Some("1.0 MB of 4.0 MB"));
    let packing = Progress {
        step: Step::Packing,
        done: 0,
        total: 0,
    };
    assert_eq!(bytes_detail(&packing), None);
}

#[test]
fn large_counts_group_their_thousands() {
    assert_eq!(group_thousands(0), "0");
    assert_eq!(group_thousands(999), "999");
    assert_eq!(group_thousands(1000), "1,000");
    assert_eq!(group_thousands(1_234_567), "1,234,567");
}

#[test]
fn step_label_lowercases_this_computer_mid_sentence() {
    assert_eq!(mid("This computer"), "this computer");
    assert_eq!(mid("Railway Studio"), "Railway Studio");
    assert_eq!(
        step_label(
            Step::HandingOver,
            &moving("This computer", "Railway", true, false)
        ),
        "Finish the hand-over on this computer"
    );
    assert_eq!(
        step_label(
            Step::Sending,
            &moving("Railway", "This computer", false, false)
        ),
        "Send it to this computer"
    );
}

#[test]
fn background_move_keeps_progress_and_result_until_opened() {
    let mut data = moving("local", "remote", false, true);
    assert!(!data.hide_if_running());
    data.phase = Phase::Running(Progress {
        step: Step::Sending,
        done: 1024,
        total: 2048,
    });
    assert!(data.hide_if_running());
    let (action, detail) = data.background_status().unwrap();
    assert_eq!(action, "View Progress");
    assert!(detail.contains("local → remote: Sending"));
    assert!(detail.contains(" of "));
    data.phase = Phase::Done(Box::new(MoveReport {
        manifest: Manifest::default(),
        bytes: 2048,
        notes: vec![],
        cli_notes: vec![],
    }));
    assert_eq!(data.background_status().unwrap().0, "View Report");
    assert!(!data.hide_if_running());
}

#[test]
fn merge_report_condenses_routine_notes_and_keeps_warnings_visible() {
    let lines = report_lines(&[
        "Added 316 other records.".into(),
        "Kept this server's version of what both had (the same id or the same content): 7 bots, 30 chats and 1,868 messages.".into(),
        "Kept this server's copy of 29 files both had.".into(),
        "Filled in settings this server lacked: profiles abc-123.".into(),
        "Filled in secrets this server lacked: service_key.".into(),
        "Left out 2 records.".into(),
        "Sign out on the old server.".into(),
    ]);
    assert_eq!(
        lines.summary,
        [
            "Added 316 records.",
            "Left out 2 records.",
            "Sign out on the old server."
        ]
    );
    assert_eq!(
        lines.details,
        [
            "Kept 7 bots, 30 chats and 1,868 messages.",
            "Kept 29 files.",
            "Imported missing settings.",
            "Imported missing credentials."
        ]
    );
}
