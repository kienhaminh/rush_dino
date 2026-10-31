//! Failure modes: a refused write outside the workspace, a path that does not exist and a
//! `read` call are listed as changed; a relative and an absolute path to the same file are
//! listed twice.
use rushdino_common::models::{Message, Role, ToolCall};
use serde_json::json;

use super::changed_files;

fn calls(calls: Vec<(&str, serde_json::Value)>) -> Message {
    let mut message = Message::new("a".to_owned(), Role::Assistant, String::new());
    message.tool_calls = Some(
        calls
            .into_iter()
            .enumerate()
            .map(|(index, (name, arguments))| ToolCall {
                id: format!("call_{index}"),
                name: name.to_owned(),
                arguments,
            })
            .collect(),
    );
    message
}

#[test]
fn changed_files_lists_written_files_inside_the_workspace_once() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("work/src")).unwrap();
    let workspace = root.path().join("work").canonicalize().unwrap();
    std::fs::write(workspace.join("src/lib.rs"), "fn main() {}").unwrap();
    std::fs::write(workspace.join("notes.md"), "notes").unwrap();
    std::fs::write(root.path().join("outside.txt"), "kept").unwrap();
    let transcript = vec![
        calls(vec![
            ("write", json!({"path": "src/lib.rs", "content": "x"})),
            ("edit", json!(r#"{"path": "notes.md"}"#)),
            ("read", json!({"path": "src/lib.rs"})),
        ]),
        calls(vec![
            (
                "write",
                json!({"path": workspace.join("src/lib.rs").display().to_string()}),
            ),
            (
                "write",
                json!({"path": root.path().join("outside.txt").display().to_string()}),
            ),
            ("write", json!({"path": "missing.txt"})),
        ]),
    ];

    assert_eq!(
        changed_files(&transcript, &workspace),
        ["notes.md", "src/lib.rs"]
    );
}
