use std::{sync::Arc, time::Duration};

use serde_json::json;

use super::*;

fn gate() -> Arc<StudioActionGate> {
    Arc::new(StudioActionGate::with_timeouts(
        Duration::from_secs(30),
        Duration::from_secs(5),
    ))
}

/// The next call the page claims, or a panic after five seconds.
async fn next_call(gate: &StudioActionGate) -> ActionCall {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(call) = gate.poll("conv").pop() {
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
        gate.poll("conv").is_empty(),
        "opening the page claims nothing"
    );
    let caller = {
        let gate = gate.clone();
        tokio::spawn(async move { gate.call("conv", "addTrack", json!({"name": "Bass"})).await })
    };
    let call = next_call(&gate).await;
    assert_eq!(call.name, "addTrack");
    assert_eq!(call.input, json!({"name": "Bass"}));
    assert!(gate.poll("conv").is_empty(), "a call is delivered once");
    gate.resolve("conv", &call.id, Ok(json!({"id": 3})))
        .unwrap();
    assert_eq!(caller.await.unwrap().unwrap(), json!({"id": 3}));
}

#[tokio::test]
async fn an_app_error_reaches_the_agent() {
    let gate = gate();
    gate.poll("conv");
    let caller = {
        let gate = gate.clone();
        tokio::spawn(async move { gate.call("conv", "addTrack", json!({})).await })
    };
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
    gate.poll("conv");
    let caller = {
        let gate = gate.clone();
        tokio::spawn(async move { gate.call("conv", "addTrack", json!({})).await })
    };
    let call = next_call(&gate).await;
    let error = caller.await.unwrap().unwrap_err();
    assert!(error.to_string().contains("did not answer"), "{error}");
    assert!(gate.resolve("conv", &call.id, Ok(json!(1))).is_err());
}

#[tokio::test]
async fn a_page_that_stopped_polling_is_closed() {
    let gate = StudioActionGate::with_timeouts(Duration::from_millis(200), Duration::from_secs(5));
    gate.poll("conv");
    assert!(gate.is_open("conv"));
    tokio::time::sleep(Duration::from_millis(250)).await;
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
    gate.poll("conv");
    gate.poll("other");
    let caller = {
        let gate = gate.clone();
        tokio::spawn(async move { gate.call("conv", "addTrack", json!({})).await })
    };
    let call = next_call(&gate).await;
    assert!(gate.poll("other").is_empty());
    assert!(gate.resolve("other", &call.id, Ok(json!(1))).is_err());
    gate.resolve("conv", &call.id, Ok(json!(2))).unwrap();
    assert_eq!(caller.await.unwrap().unwrap(), json!(2));
}

#[tokio::test]
async fn closing_the_page_fails_waiting_calls_at_once() {
    let gate = gate();
    gate.poll("conv");
    let caller = {
        let gate = gate.clone();
        tokio::spawn(async move { gate.call("conv", "addTrack", json!({})).await })
    };
    let call = next_call(&gate).await;
    gate.close("conv");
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
    gate.poll("conv");
    let caller = {
        let gate = gate.clone();
        tokio::spawn(async move { gate.call("conv", "addTrack", json!({})).await })
    };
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
        gate.poll("conv").is_empty(),
        "the cancelled call is not delivered"
    );
    assert!(gate.sessions()["conv"].waiting.is_empty());
}
