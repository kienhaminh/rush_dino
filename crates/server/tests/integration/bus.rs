use rushdino_server::runtime::{ConversationEvent, RunBus};

#[test]
fn tracks_single_active_run_status_tools_and_completion() {
    let bus = RunBus::new();
    let mut rx = bus.subscribe("desktop");

    let (snap, _cancel) = bus
        .begin_run(
            "r1".into(),
            "main".into(),
            "desktop".into(),
            Some("openai".into()),
            Some("gpt-5".into()),
        )
        .unwrap();
    assert_eq!(snap.bot_id, "main");
    assert_eq!(snap.state, "running");
    assert!(matches!(rx.try_recv(), Ok(ConversationEvent::Changed)));

    // Second concurrent run on the same conversation is rejected.
    let err = bus
        .begin_run("r2".into(), "main".into(), "desktop".into(), None, None)
        .unwrap_err();
    assert!(err.contains("already has an active run"));

    bus.set_status("r1", "Reading files".into());
    bus.set_active_tool("r1", Some("read_file".into()));
    let active = bus.active_run_for("desktop").unwrap();
    assert_eq!(active.plan.len(), 1);
    assert_eq!(active.plan[0].title, "Reading files");
    assert_eq!(active.active_tool.as_deref(), Some("read_file"));

    bus.finish_run("r1", "completed", None);
    assert!(bus.active_run_for("desktop").is_none());
    let final_snap = bus.get_run("r1").unwrap();
    assert_eq!(final_snap.state, "completed");
    assert!(final_snap.active_tool.is_none());
    assert!(final_snap.plan.is_empty());
}

#[test]
fn abort_cancels_token_and_broadcasts_change() {
    let bus = RunBus::new();
    let mut rx = bus.subscribe("desktop");

    let (_snap, cancel) = bus
        .begin_run("r1".into(), "main".into(), "desktop".into(), None, None)
        .unwrap();
    let _ = rx.try_recv();
    assert!(!cancel.is_cancelled());

    let aborted = bus.abort_run("r1").unwrap();
    assert_eq!(aborted.abort_requested, Some(true));
    assert!(cancel.is_cancelled());
    assert!(matches!(rx.try_recv(), Ok(ConversationEvent::Changed)));
}
