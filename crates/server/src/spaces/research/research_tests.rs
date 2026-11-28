use std::collections::BTreeMap;

use super::*;

fn fields() -> RunFields {
    RunFields {
        backend: "local".into(),
        status: "running".into(),
        sessions_done: 0,
        sessions_total: None,
        metrics: BTreeMap::from([("success".to_owned(), 50.0)]),
        series: vec![],
    }
}

#[test]
fn run_input_merges_metrics_and_removes_null_ones() {
    let input = RunInput {
        backend: Some("Modal".into()),
        status: Some("done".into()),
        metrics: Some(BTreeMap::from([
            ("success".to_owned(), None),
            ("questions".to_owned(), Some(1.8)),
        ])),
        series: Some(vec![50.0, 60.0]),
        ..Default::default()
    };
    let out = apply_run_input(fields(), input).unwrap();
    assert_eq!(out.backend, "modal");
    assert_eq!(out.status, "done");
    assert_eq!(out.metrics, BTreeMap::from([("questions".to_owned(), 1.8)]));
    assert_eq!(out.series, vec![50.0, 60.0]);
}

#[test]
fn run_input_refuses_bad_values() {
    let bad_status = RunInput {
        status: Some("exploded".into()),
        ..Default::default()
    };
    assert!(apply_run_input(fields(), bad_status).is_err());
    let bad_series = RunInput {
        series: Some(vec![f64::NAN]),
        ..Default::default()
    };
    assert!(apply_run_input(fields(), bad_series).is_err());
    let bad_name = RunInput {
        metrics: Some(BTreeMap::from([("a\nb".to_owned(), Some(1.0))])),
        ..Default::default()
    };
    assert!(apply_run_input(fields(), bad_name).is_err());
}
