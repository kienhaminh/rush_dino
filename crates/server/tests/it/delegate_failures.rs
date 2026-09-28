//! A delegated agent whose model is rate-limited.
//!
//! - The `delegate` result reaches the model as `rate_limited`, names the
//!   agent's model as what failed, and carries a `Next:` line.
//! - The delegating turn still completes.
//!
//! Failure modes this guards:
//! - the failure reads as the `delegate` tool itself being rate-limited, with
//!   nothing saying it was the delegated agent's model;
//! - the child's provider failure ends the delegating turn.
//!
//! Writes `delegate_rate_limited.json` to `$CARGO_TARGET_TMPDIR`.
use serde_json::json;

use crate::support::{server::write_artifact, tool_llm::ToolHarness};

const MARKER: &str = "You answer from a rate-limited model.";

#[tokio::test]
async fn a_rate_limited_delegate_names_the_agents_model() {
    let home = tempfile::tempdir().expect("temp home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    std::fs::write(
        home.path().join("agents/limited.md"),
        format!("---\nname: limited\ndescription: answers slowly\n---\n\n{MARKER}\n"),
    )
    .expect("write agent");
    *h.llm.rate_limit_system_with.lock().unwrap() = Some(MARKER.to_owned());

    let result = h
        .tool(
            "desktop",
            "delegate",
            json!({"agent_name": "limited", "task": "Summarise the index."}),
        )
        .await;
    assert!(
        result.starts_with("[tool_error:delegate] rate_limited: limited's model: HTTP 429"),
        "{result}"
    );
    assert!(result.contains("\nNext: "), "{result}");

    write_artifact("delegate_rate_limited.json", &json!({"result": result}));
}
