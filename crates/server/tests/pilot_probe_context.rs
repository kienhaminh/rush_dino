#[path = "support/pilot_work.rs"]
mod fixture;
#[path = "support/pilot_probes.rs"]
mod probes;
mod support;

use axum::http::StatusCode;
use fixture::*;
use probes::*;
use rushdino_common::orchestration::{ProbeClass, ProbeTask};
use serde_json::Value;

#[tokio::test]
async fn shell_evidence_does_not_qualify_a_different_desktop_child_context() {
    let root = tempfile::tempdir().unwrap();
    let executable = write_probe_executable(root.path(), "probe-context");
    let fake = fake_probe_config(root.path(), &executable, "shell", 5_000);
    let mut config = fixture::config(root.path());
    setup_fake_profile(&mut config, "fake", fake.clone());
    set_budget_limits(&mut config, 30, 100, 300);
    let app = support::build_test_app(root.path(), config.clone(), credentials(SECRET)).await;
    let work = envelope();
    let id = work["workId"].as_str().unwrap().to_owned();
    let (status, receipt) = request(app.clone(), "POST", "/api/orchestration/works", work).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{receipt}");
    let (_, _, observed) = submit_work_probe(
        app.clone(),
        &id,
        "fake",
        ProbeTask::Planner,
        ProbeClass::Metadata,
        None,
    )
    .await;
    assert_eq!(observed["result"]["code"], "probe_supported");
    let original_context = observed["contextFingerprint"].clone();
    drop(app);

    let desktop = root.path().join("desktop-context");
    std::fs::create_dir_all(&desktop).unwrap();
    let desktop = desktop.canonicalize().unwrap();
    for dimension in ["account", "PATH", "HOME", "config_dir", "keychain_scope"] {
        let mut child_config = config.clone();
        let mut child = fake.clone();
        match dimension {
            "account" => child.account_id = "desktop".to_owned(),
            "PATH" => child.path.push(desktop.clone()),
            "HOME" => child.home = desktop.clone(),
            "config_dir" => child.config_dir = desktop.clone(),
            "keychain_scope" => child.keychain_scope = "desktop-keychain".to_owned(),
            _ => unreachable!(),
        }
        setup_fake_profile(&mut child_config, "fake", child);
        let app = support::build_test_app(root.path(), child_config, credentials(SECRET)).await;
        let (status, report) = request(
            app,
            "GET",
            &connections_path(&id, ProbeTask::Planner),
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{dimension}: {report}");
        let item = connection_item(&report, "fake");
        assert_ne!(item["contextFingerprint"], original_context, "{dimension}");
        assert_eq!(item["readiness"], "unknown", "{dimension}: {item}");
        assert_eq!(item["qualifiedEvidenceIds"], serde_json::json!([]));
        assert!(item["reasons"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["code"] == "evidence_stale"));
        assert_eq!(
            launch_count(&fake),
            1,
            "inspection must not invoke or log in"
        );
    }

    // A changed binary at the same configured path also invalidates its receipt.
    std::fs::write(
        &executable,
        format!("{FAKE_PROBE_SCRIPT}\n# new fixture build\n"),
    )
    .unwrap();
    let app = support::build_test_app(root.path(), config, credentials(SECRET)).await;
    let (_, report) = request(
        app,
        "GET",
        &connections_path(&id, ProbeTask::Planner),
        Value::Null,
    )
    .await;
    let item = connection_item(&report, "fake");
    assert_ne!(item["contextFingerprint"], original_context);
    assert_eq!(item["qualifiedEvidenceIds"], serde_json::json!([]));
    assert_eq!(launch_count(&fake), 1);
}

#[tokio::test]
async fn unchanged_context_loses_qualification_when_evidence_expires() {
    let root = tempfile::tempdir().unwrap();
    let executable = write_probe_executable(root.path(), "probe-freshness");
    let mut fake = fake_probe_config(root.path(), &executable, "freshness", 5_000);
    fake.freshness_seconds = 1;
    let mut config = fixture::config(root.path());
    setup_fake_profile(&mut config, "fake", fake.clone());
    set_budget_limits(&mut config, 30, 100, 300);
    let app = support::build_test_app(root.path(), config, credentials(SECRET)).await;
    let work = envelope();
    let id = work["workId"].as_str().unwrap().to_owned();
    let (status, receipt) = request(app.clone(), "POST", "/api/orchestration/works", work).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{receipt}");
    let (_, _, observed) = submit_work_probe(
        app.clone(),
        &id,
        "fake",
        ProbeTask::Planner,
        ProbeClass::Metadata,
        None,
    )
    .await;
    assert_eq!(observed["result"]["code"], "probe_supported");
    tokio::time::sleep(std::time::Duration::from_millis(1_100)).await;
    let (_, report) = request(
        app,
        "GET",
        &connections_path(&id, ProbeTask::Planner),
        Value::Null,
    )
    .await;
    let item = connection_item(&report, "fake");
    assert_eq!(item["contextFingerprint"], observed["contextFingerprint"]);
    assert_eq!(item["qualifiedEvidenceIds"], serde_json::json!([]));
    assert!(item["reasons"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["code"] == "evidence_stale"));
    assert_eq!(launch_count(&fake), 1);
}
