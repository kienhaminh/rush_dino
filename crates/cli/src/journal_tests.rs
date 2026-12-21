use super::*;

#[test]
fn record_retains_first_payload_and_reuses_matching_request() {
    let home = tempfile::tempdir().unwrap();
    let payload = json!({"message": "hello"});
    assert!(matches!(
        record(home.path(), "request-1", &payload, "/api/runs"),
        Ok(Recorded::New)
    ));
    assert!(matches!(
        record(home.path(), "request-1", &payload, "/api/runs"),
        Ok(Recorded::Retry)
    ));
    let changed = json!({"message": "changed"});
    let error = match record(home.path(), "request-1", &changed, "/api/runs") {
        Ok(_) => panic!("a changed payload must not reuse a journal entry"),
        Err(error) => error,
    };
    assert!(matches!(error, AppError::Conflict(_)));
    let entries: Vec<_> = fs::read_dir(home.path().join("tmp/command-journal"))
        .unwrap()
        .collect();
    assert_eq!(entries.len(), 1);
    let saved: Value =
        serde_json::from_slice(&fs::read(entries[0].as_ref().unwrap().path()).unwrap()).unwrap();
    assert_ne!(saved["payloadDigest"], payload_digest(&changed));
    assert_eq!(saved["payload"], payload);
    assert_eq!(saved["requestId"], "request-1");
    assert!(matches!(
        record(home.path(), "request-1", &payload, "/api/other"),
        Err(AppError::Conflict(_))
    ));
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
                let payload = json!({"value": value});
                barrier.wait();
                (
                    payload_digest(&payload),
                    record(&home, "same-request", &payload, "/api/runs"),
                )
            })
        })
        .collect();
    let results: Vec<_> = tasks.into_iter().map(|task| task.join().unwrap()).collect();
    let winners: Vec<_> = results
        .iter()
        .filter(|(_, result)| matches!(result, Ok(Recorded::New)))
        .collect();
    assert_eq!(winners.len(), 1);
    assert_eq!(
        results
            .iter()
            .filter(|(_, result)| matches!(result, Err(AppError::Conflict(_))))
            .count(),
        1
    );
    let entry = fs::read_dir(home.path().join("tmp/command-journal"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap();
    let saved: Value = serde_json::from_slice(&fs::read(entry.path()).unwrap()).unwrap();
    assert_eq!(saved["payloadDigest"], winners[0].0);
}
