use super::*;

#[tokio::test]
async fn disabled_remote_port_reports_how_to_enable_it() {
    let mut checks = Vec::new();
    let home = tempfile::tempdir().expect("home");
    remote_port_checks(&AppConfig::default(), home.path(), &mut checks).await;

    assert_eq!(checks.len(), 1);
    assert_eq!(checks[0].name, "Remote port");
    assert_eq!(checks[0].status, Status::Warn);
    assert!(checks[0]
        .fix
        .as_deref()
        .is_some_and(|fix| fix.contains("rushdino init --remote")));
}

#[test]
fn clock_skew_reads_http_dates() {
    let now = chrono::DateTime::parse_from_rfc3339("2026-12-09T06:00:30Z")
        .unwrap()
        .with_timezone(&chrono::Utc);
    assert_eq!(
        clock_skew_secs("Wed, 09 Dec 2026 06:00:00 GMT", now),
        Some(30)
    );
    assert_eq!(
        clock_skew_secs("Wed, 09 Dec 2026 06:02:30 GMT", now),
        Some(-120)
    );
    assert_eq!(clock_skew_secs("yesterday", now), None);
}
