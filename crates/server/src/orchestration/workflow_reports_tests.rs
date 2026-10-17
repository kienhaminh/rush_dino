use super::*;

#[test]
fn a_report_still_writing_after_the_limit_is_unavailable() {
    let slots = ReportSlots::default();
    let now = Instant::now();
    slots.start("fresh", now);
    slots.start("stale", now - REPORT_LIMIT - Duration::from_secs(1));
    let snapshot = slots.snapshot(now);
    assert!(matches!(snapshot["fresh"], WorkflowReport::Writing));
    assert!(matches!(snapshot["stale"], WorkflowReport::Unavailable));
}

#[test]
fn finished_reports_are_kept_until_delivered() {
    let slots = ReportSlots::default();
    let now = Instant::now();
    slots.start("a", now);
    slots.finish("a", Some("Xong rồi.".into()));
    slots.start("b", now);
    slots.finish("b", None);
    let snapshot = slots.snapshot(now);
    assert!(matches!(&snapshot["a"], WorkflowReport::Written(text) if text == "Xong rồi."));
    assert!(matches!(snapshot["b"], WorkflowReport::Unavailable));
    slots.delivered("a");
    assert!(!slots.snapshot(now).contains_key("a"));
}
