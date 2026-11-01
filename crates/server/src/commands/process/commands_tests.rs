use serde::de::DeserializeOwned;
use serde_json::{json, Value};

use super::*;

fn refusal<T: DeserializeOwned>(arguments: Value) -> Option<String> {
    parse_arguments::<T>(arguments)
        .err()
        .map(|error| error.message)
}

#[test]
fn null_leaves_each_optional_argument_at_its_default() {
    let refused: Vec<String> = [
        refusal::<LaunchArgs>(json!({"workspaceId": "w", "argv": ["ls"],
            "cwd": null, "env": null, "timeoutMs": null, "mode": "oneshot"})),
        refusal::<GetArgs>(json!({"executionId": "e",
            "stdoutOffset": null, "stderrOffset": null, "maxBytes": null})),
        refusal::<WaitArgs>(json!({"executionId": "e", "cursor": null,
            "timeoutMs": null, "stdoutOffset": null, "stderrOffset": null, "maxBytes": null})),
        refusal::<InputArgs>(json!({"executionId": "e", "sessionId": "s",
            "data": null, "encoding": null, "closeInput": null})),
    ]
    .into_iter()
    .flatten()
    .collect();
    assert_eq!(refused, Vec::<String>::new());
}
