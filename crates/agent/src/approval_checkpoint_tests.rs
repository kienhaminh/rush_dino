use std::sync::Arc;

use serde_json::json;

use super::{merge_chains, resume_tool, scope, ApprovalCheckpointStore, UNKNOWN_EFFECT};
use crate::system_broker::InputRequest;

#[test]
fn merge_keeps_a_sibling_the_later_snapshot_omits() {
    let mut existing = json!({
        "gen": 2,
        "react": {
            "gen": 2,
            "completed": {"0": ["done", false, 1, null, null]},
            "children": {"0": {"gen": 2, "metadata": {"child_run_id": "child-a"}}}
        }
    });
    let incoming = json!({
        "gen": 1,
        "react": {
            "gen": 1,
            "children": {"1": {"gen": 1, "metadata": {"child_run_id": "child-b"}}}
        }
    });
    merge_chains(&mut existing, &incoming);
    assert_eq!(
        existing["react"]["children"]["0"]["metadata"]["child_run_id"],
        "child-a"
    );
    assert_eq!(
        existing["react"]["children"]["1"]["metadata"]["child_run_id"],
        "child-b"
    );
    assert!(existing["react"]["completed"]["0"].is_array());
}

#[tokio::test]
async fn a_started_shell_without_a_receipt_is_not_run_again() {
    scope(json!({"react": {"started": {"0": true}}}), async {
        assert!(!resume_tool("bash", "0"));
        assert!(resume_tool("read", "0"));
        assert!(resume_tool("delegate", "0"));
        assert!(resume_tool("bash", "1"));
    })
    .await;
    let _ = UNKNOWN_EFFECT;
}

#[tokio::test]
async fn a_second_approval_does_not_replace_the_first() {
    let (runtime, pool) = crate::runtime::AgentRuntime::in_memory().await;
    let _runtime = runtime;
    sqlx::query("INSERT INTO runtime_runs(id,kind,state,title,provider,model,created_at,updated_at) VALUES('root','assistant','running','test','test','test','2020-01-01T00:00:00Z','2020-01-01T00:00:00Z')")
        .execute(&*pool).await.unwrap();
    let store = ApprovalCheckpointStore::new(Arc::clone(&pool));
    for (id, command) in [("a", "echo one"), ("b", "echo two")] {
        let mut request: InputRequest = serde_json::from_value(json!({
            "requestId": id,
            "sessionId": "s",
            "conversationId": "c",
            "runId": "root",
            "createdAt": "t",
            "payload": {"spec": {"kind": "question", "title": command, "fields": []}}
        }))
        .unwrap();
        request.run_id = Some("root".into());
        store
            .publish(
                &request,
                &json!({"react": {"children": {id: {"metadata": {"command": command}}}}}),
            )
            .await
            .unwrap();
    }
    let pending = store.pending().await.unwrap();
    let mut titles: Vec<_> = pending
        .iter()
        .map(|request| request.payload.spec.title.clone())
        .collect();
    titles.sort();
    assert_eq!(titles, ["echo one", "echo two"]);
}
