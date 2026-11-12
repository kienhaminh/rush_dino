use super::*;

#[test]
fn record_retains_first_payload_and_reuses_matching_request() {
    let home = tempfile::tempdir().unwrap();
    let mut request = CommandRequest {
        protocol_version: 1,
        command_id: "machine.status".into(),
        contract_version: 1,
        request_id: "request-1".into(),
        arguments: json!({}),
        task_id: None,
    };
    assert!(matches!(
        record(home.path(), &request, "local"),
        Ok(Recorded::New)
    ));
    assert!(matches!(
        record(home.path(), &request, "local"),
        Ok(Recorded::Retry)
    ));
    request.arguments = json!({"changed": true});
    let error = match record(home.path(), &request, "local") {
        Ok(_) => panic!("a changed payload must not reuse a journal entry"),
        Err(error) => error,
    };
    assert_eq!(error.code, ErrorCode::RequestConflict);
    let entries: Vec<_> = fs::read_dir(home.path().join("command-journal"))
        .unwrap()
        .collect();
    assert_eq!(entries.len(), 1);
    let saved: Value =
        serde_json::from_slice(&fs::read(entries[0].as_ref().unwrap().path()).unwrap()).unwrap();
    assert_ne!(saved["payloadDigest"], request.payload_digest());
    assert_eq!(saved["request"]["arguments"], json!({}));
    assert_eq!(saved["request"]["requestId"], "request-1");
    request.arguments = json!({});
    assert!(
        matches!(record(home.path(), &request, "another-route"), Err(error) if error.code == ErrorCode::RequestConflict)
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(entries[0].as_ref().unwrap().path())
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }
}

#[test]
fn concurrent_distinct_payloads_do_not_overwrite_each_other() {
    use std::sync::{Arc, Barrier};
    let home = tempfile::tempdir().unwrap();
    let barrier = Arc::new(Barrier::new(2));
    let tasks: Vec<_> = [1, 2]
        .into_iter()
        .map(|value| {
            let home = home.path().to_path_buf();
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                let request = CommandRequest {
                    protocol_version: 1,
                    command_id: "machine.status".into(),
                    contract_version: 1,
                    request_id: "same-request".into(),
                    arguments: json!({"value": value}),
                    task_id: None,
                };
                barrier.wait();
                (request.payload_digest(), record(&home, &request, "local"))
            })
        })
        .collect();
    let results: Vec<_> = tasks.into_iter().map(|task| task.join().unwrap()).collect();
    let winners: Vec<_> = results
        .iter()
        .filter(|(_, result)| matches!(result, Ok(Recorded::New)))
        .collect();
    assert_eq!(winners.len(), 1);
    assert_eq!(results.iter().filter(|(_, result)| matches!(result, Err(error) if error.code == ErrorCode::RequestConflict)).count(), 1);
    let entry = fs::read_dir(home.path().join("command-journal"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap();
    let saved: Value = serde_json::from_slice(&fs::read(entry.path()).unwrap()).unwrap();
    assert_eq!(saved["payloadDigest"], winners[0].0);
}
