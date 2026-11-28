use super::*;

fn fields(metrics: &[&str], series: Option<&str>) -> RunFieldArgs {
    RunFieldArgs {
        label: None,
        backend: Some("modal".into()),
        status: None,
        done: Some(26),
        total: Some(40),
        metrics: metrics.iter().map(|m| (*m).to_owned()).collect(),
        series: series.map(str::to_owned),
        json: false,
    }
}

#[test]
fn run_body_parses_metrics_and_series() {
    let body = run_body(fields(
        &["success=75.1", "questions = 1.8"],
        Some("50, 60,75.1"),
    ))
    .unwrap();
    assert_eq!(body["backend"], "modal");
    assert_eq!(body["sessionsDone"], 26);
    assert_eq!(body["metrics"]["success"], 75.1);
    assert_eq!(body["metrics"]["questions"], 1.8);
    assert_eq!(body["series"], serde_json::json!([50.0, 60.0, 75.1]));
}

#[test]
fn run_body_refuses_malformed_metrics() {
    assert!(run_body(fields(&["success"], None)).is_err());
    assert!(run_body(fields(&["success=high"], None)).is_err());
    assert!(run_body(fields(&[], Some("1,x"))).is_err());
}
