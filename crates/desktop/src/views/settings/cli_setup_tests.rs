//! Failure modes this guards:
//! - a sign-in that waits on the person reads as still starting, or hides what to do;
//! - a failed install shows no reason;
//! - a sign-in button appears for a CLI the server cannot sign in for you.
use serde_json::json;

use super::*;

fn setup(value: serde_json::Value) -> CliSetup {
    serde_json::from_value(value).expect("setup")
}

#[test]
fn reads_what_to_do_from_each_state() {
    let codex = setup(json!({
        "id": "s1", "cli": "codex", "kind": "sign_in", "state": "waiting",
        "url": "https://auth.openai.com/codex/device", "code": "ABCD-EFGHI", "asksForCode": false,
        "message": null
    }));
    let (title, tone, label, detail) = setup_copy("OpenAI Codex", &codex);
    assert_eq!(title, "Sign in to OpenAI Codex on the server");
    assert_eq!((tone, label), (DotTone::Live, "Waiting for you"));
    assert_eq!(
        detail.as_deref(),
        Some("Open the sign-in page and enter this code there.")
    );
    assert!(!codex.finished());

    let claude = setup(json!({
        "id": "s2", "cli": "claude", "kind": "sign_in", "state": "waiting",
        "url": "https://claude.ai/oauth/authorize?x", "asksForCode": true
    }));
    let (_, _, _, detail) = setup_copy("Claude Code", &claude);
    assert!(detail.is_some_and(|d| d.contains("paste the code")));

    let failed = setup(json!({
        "id": "s3", "cli": "opencode", "kind": "install", "state": "failed",
        "message": "'tar' is required but not installed."
    }));
    let (title, tone, label, detail) = setup_copy("OpenCode", &failed);
    assert_eq!(title, "Install OpenCode on the server");
    assert_eq!((tone, label), (DotTone::Bad, "Install failed"));
    assert_eq!(
        detail.as_deref(),
        Some("'tar' is required but not installed.")
    );
    assert!(failed.finished());

    let done = setup(
        json!({ "id": "s4", "cli": "claude", "kind": "install", "state": "done", "message": "Installed at /data/home/.local/bin/claude" }),
    );
    assert_eq!(setup_copy("Claude Code", &done).2, "Installed");
}

#[test]
fn only_codex_and_claude_sign_in_through_the_server() {
    assert!(relays_sign_in("codex"));
    assert!(relays_sign_in("claude"));
    assert!(!relays_sign_in("antigravity"));
    assert!(!relays_sign_in("opencode"));
}
