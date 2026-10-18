use std::{sync::Arc, time::Duration};

use serde_json::json;

use super::*;

fn gate() -> Arc<StudioActionGate> {
    Arc::new(StudioActionGate::with_timeouts(
        Duration::from_secs(30),
        Duration::from_secs(5),
    ))
}

fn spawn_call(gate: &Arc<StudioActionGate>) -> tokio::task::JoinHandle<Result<Value>> {
    let gate = gate.clone();
    tokio::spawn(async move { gate.call("conv", "addTrack", json!({})).await })
}

/// The next call the page claims, or a panic after five seconds.
async fn next_call(gate: &StudioActionGate) -> ActionCall {
    claim(gate, "page").await
}

/// The next call page `host` claims, or a panic after five seconds.
async fn claim(gate: &StudioActionGate, host: &str) -> ActionCall {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(call) = gate.poll("conv", host).pop() {
                return call;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the page claims the call")
}

#[tokio::test]
async fn a_call_without_an_open_studio_is_unavailable_at_once() {
    let gate = gate();
    let error = gate.call("conv", "addTrack", json!({})).await.unwrap_err();
    assert!(error.to_string().contains(UNAVAILABLE), "{error}");
}

#[tokio::test]
async fn the_open_page_receives_the_call_and_its_result_reaches_the_agent() {
    let gate = gate();
    assert!(
        gate.poll("conv", "page").is_empty(),
        "opening the page claims nothing"
    );
    let caller = {
        let gate = gate.clone();
        tokio::spawn(async move { gate.call("conv", "addTrack", json!({"name": "Bass"})).await })
    };
    let call = next_call(&gate).await;
    assert_eq!(call.name, "addTrack");
    assert_eq!(call.input, json!({"name": "Bass"}));
    assert!(
        gate.poll("conv", "page").is_empty(),
        "a call is delivered once"
    );
    gate.resolve("conv", &call.id, Ok(json!({"id": 3})))
        .unwrap();
    assert_eq!(caller.await.unwrap().unwrap(), json!({"id": 3}));
}

#[tokio::test]
async fn an_app_error_reaches_the_agent() {
    let gate = gate();
    gate.poll("conv", "page");
    let caller = spawn_call(&gate);
    let call = next_call(&gate).await;
    gate.resolve("conv", &call.id, Err("name is required".into()))
        .unwrap();
    let error = caller.await.unwrap().unwrap_err();
    assert!(error.to_string().contains("name is required"), "{error}");
}

#[tokio::test]
async fn an_unanswered_call_times_out_and_is_forgotten() {
    let gate = Arc::new(StudioActionGate::with_timeouts(
        Duration::from_secs(30),
        Duration::from_millis(300),
    ));
    gate.poll("conv", "page");
    let caller = spawn_call(&gate);
    let call = next_call(&gate).await;
    let error = caller.await.unwrap().unwrap_err();
    assert!(error.to_string().contains("did not answer"), "{error}");
    assert!(gate.resolve("conv", &call.id, Ok(json!(1))).is_err());
}

/// Moves every page's last poll `by` into the past.
fn age(gate: &StudioActionGate, by: Duration) {
    for session in gate.sessions().values_mut() {
        for seen in session.hosts.values_mut() {
            *seen -= by;
        }
    }
}

#[tokio::test]
async fn a_page_that_stopped_polling_is_closed() {
    let gate = StudioActionGate::with_timeouts(Duration::from_secs(60), Duration::from_secs(5));
    gate.poll("conv", "page");
    assert!(gate.is_open("conv"));
    age(&gate, Duration::from_secs(59));
    assert!(gate.is_open("conv"));
    age(&gate, Duration::from_secs(2));
    assert!(!gate.is_open("conv"));
    assert!(gate
        .call("conv", "addTrack", json!({}))
        .await
        .unwrap_err()
        .to_string()
        .contains(UNAVAILABLE));
}

#[tokio::test]
async fn results_are_scoped_to_their_session() {
    let gate = gate();
    gate.poll("conv", "page");
    gate.poll("other", "page");
    let caller = spawn_call(&gate);
    let call = next_call(&gate).await;
    assert!(gate.poll("other", "page").is_empty());
    assert!(gate.resolve("other", &call.id, Ok(json!(1))).is_err());
    gate.resolve("conv", &call.id, Ok(json!(2))).unwrap();
    assert_eq!(caller.await.unwrap().unwrap(), json!(2));
}

#[tokio::test]
async fn closing_the_page_fails_waiting_calls_at_once() {
    let gate = gate();
    gate.poll("conv", "page");
    let caller = spawn_call(&gate);
    let call = next_call(&gate).await;
    gate.close("conv", "page");
    let error = tokio::time::timeout(Duration::from_secs(1), caller)
        .await
        .expect("the call ends before its timeout")
        .unwrap()
        .unwrap_err();
    assert!(error.to_string().contains(UNAVAILABLE), "{error}");
    assert!(!error.to_string().contains("failed:"), "{error}");
    assert!(!gate.is_open("conv"));
    assert!(gate.resolve("conv", &call.id, Ok(json!(1))).is_err());
}

#[tokio::test]
async fn a_cancelled_call_leaves_nothing_behind() {
    let gate = gate();
    gate.poll("conv", "page");
    let caller = spawn_call(&gate);
    tokio::time::timeout(Duration::from_secs(5), async {
        while gate
            .sessions()
            .get("conv")
            .is_none_or(|s| s.queued.is_empty())
        {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the call is queued");
    caller.abort();
    let _ = caller.await;
    assert!(
        gate.poll("conv", "page").is_empty(),
        "the cancelled call is not delivered"
    );
    assert!(gate.sessions()["conv"].waiting.is_empty());
}

#[tokio::test]
async fn closing_one_page_leaves_calls_another_page_claimed() {
    let gate = gate();
    gate.poll("conv", "a");
    gate.poll("conv", "b");
    let caller = spawn_call(&gate);
    let call = claim(&gate, "b").await;
    gate.close("conv", "a");
    assert!(gate.is_open("conv"), "page b still hosts the session");
    gate.resolve("conv", &call.id, Ok(json!("done"))).unwrap();
    assert_eq!(caller.await.unwrap().unwrap(), json!("done"));
}

#[tokio::test]
async fn unclaimed_calls_wait_for_a_page_still_open() {
    let gate = gate();
    gate.poll("conv", "a");
    gate.poll("conv", "b");
    let caller = spawn_call(&gate);
    tokio::time::sleep(Duration::from_millis(20)).await;
    gate.close("conv", "a");
    let call = claim(&gate, "b").await;
    gate.resolve("conv", &call.id, Ok(json!(1))).unwrap();
    assert_eq!(caller.await.unwrap().unwrap(), json!(1));
}

#[tokio::test]
async fn closing_the_last_page_fails_unclaimed_calls() {
    let gate = gate();
    gate.poll("conv", "page");
    let caller = spawn_call(&gate);
    tokio::time::sleep(Duration::from_millis(20)).await;
    gate.close("conv", "page");
    let error = tokio::time::timeout(Duration::from_secs(1), caller)
        .await
        .expect("the call ends before its timeout")
        .unwrap()
        .unwrap_err();
    assert!(error.to_string().contains("was closed"), "{error}");
}

#[tokio::test]
async fn an_app_error_that_looks_like_unavailable_is_still_an_app_error() {
    let gate = gate();
    gate.poll("conv", "page");
    let caller = spawn_call(&gate);
    let call = next_call(&gate).await;
    gate.resolve("conv", &call.id, Err(format!("{UNAVAILABLE}: spoofed")))
        .unwrap();
    let error = caller.await.unwrap().unwrap_err();
    assert!(error.to_string().contains("failed:"), "{error}");
}

#[tokio::test]
async fn a_poll_that_lands_after_its_close_does_not_reopen_the_page() {
    let gate = gate();
    gate.poll("conv", "page");
    gate.close("conv", "page");
    assert!(gate.poll("conv", "page").is_empty());
    assert!(!gate.is_open("conv"), "the closed page stays closed");
    let error = gate.call("conv", "addTrack", json!({})).await.unwrap_err();
    assert!(error.to_string().contains(UNAVAILABLE), "{error}");

    // The same tab shown again polls as a new host.
    gate.poll("conv", "page-again");
    assert!(gate.is_open("conv"));
}

#[tokio::test]
async fn a_closed_page_stays_closed_only_in_its_own_session() {
    let gate = gate();
    gate.poll("conv", "page");
    gate.poll("other", "page");
    gate.close("conv", "page");
    gate.poll("other", "page");
    assert!(
        gate.is_open("other"),
        "the same host id elsewhere still polls"
    );
}

#[tokio::test]
async fn a_closed_page_may_poll_again_once_its_close_is_old() {
    let gate = StudioActionGate::with_timeouts(Duration::from_secs(60), Duration::from_secs(5));
    gate.poll("conv", "page");
    gate.close("conv", "page");
    for at in gate.closed().values_mut() {
        *at -= Duration::from_secs(61);
    }
    gate.poll("conv", "page");
    assert!(gate.is_open("conv"));
}

#[tokio::test]
async fn legacy_pages_are_never_remembered_as_closed() {
    let gate = gate();
    gate.poll("conv-a", LEGACY_HOST);
    gate.poll("conv-b", LEGACY_HOST);
    gate.close("conv-a", LEGACY_HOST);
    gate.poll("conv-b", LEGACY_HOST);
    assert!(gate.is_open("conv-b"));
    gate.poll("conv-a", LEGACY_HOST);
    assert!(gate.is_open("conv-a"), "a reloaded legacy page polls again");
}
