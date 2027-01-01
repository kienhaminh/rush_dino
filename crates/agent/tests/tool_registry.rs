mod common;

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use common::{MockModel, TempDir, text_chunk, tool_chunk, user};
use rushdino_agent::{
    react_loop::{LoopConfig, ToolExecutor, ToolOutput, run},
    tool_registry::{Tool, ToolRegistry},
    tools::{BasicToolsConfig, basic_registry},
};
use rushdino_common::models::ToolCall;
use serde_json::{Value, json};

struct StubTool {
    name: &'static str,
    reply: &'static str,
}

#[async_trait]
impl Tool for StubTool {
    fn name(&self) -> &str {
        self.name
    }

    fn description(&self) -> &str {
        "stub tool"
    }

    fn parameters(&self) -> Value {
        json!({ "type": "object" })
    }

    async fn execute(&self, _args: Value) -> ToolOutput {
        ToolOutput::ok(self.reply)
    }
}

#[test]
fn definitions_are_sorted_alphabetically() {
    let registry = ToolRegistry::new()
        .with(StubTool {
            name: "zeta",
            reply: "z",
        })
        .with(StubTool {
            name: "alpha",
            reply: "a",
        })
        .with(StubTool {
            name: "mid",
            reply: "m",
        });

    let names: Vec<String> = registry.definitions().into_iter().map(|d| d.name).collect();
    assert_eq!(names, vec!["alpha", "mid", "zeta"]);
    assert_eq!(registry.names(), vec!["alpha", "mid", "zeta"]);
    assert_eq!(registry.len(), 3);
    assert!(!registry.is_empty());
}

#[tokio::test]
async fn dispatches_replaces_and_soft_errors_unknown_tools() {
    let registry = Arc::new(
        ToolRegistry::new()
            .with(StubTool {
                name: "echo",
                reply: "first",
            })
            .with(StubTool {
                name: "echo",
                reply: "second",
            }),
    );

    let ok = registry
        .execute(&ToolCall {
            id: "1".into(),
            name: "echo".into(),
            arguments: json!({}),
        })
        .await;
    assert_eq!(ok, ToolOutput::ok("second"));

    let missing = registry
        .execute(&ToolCall {
            id: "2".into(),
            name: "nope".into(),
            arguments: json!({}),
        })
        .await;
    assert!(missing.is_error);
    assert!(missing.content.contains("unknown tool: nope"));
}

#[tokio::test]
async fn basic_registry_plugs_into_react_loop_end_to_end() {
    let tmp = TempDir::new("e2e");
    let statuses = Arc::new(Mutex::new(Vec::<String>::new()));
    let statuses_cb = Arc::clone(&statuses);
    let registry = basic_registry(BasicToolsConfig::new(&tmp.0).with_status_callback(Arc::new(
        move |line| {
            statuses_cb.lock().unwrap().push(line);
        },
    )));
    assert_eq!(
        registry.names(),
        vec![
            "bash",
            "read_file",
            "update_status",
            "web_fetch",
            "write_file"
        ]
    );

    let (model, _) = MockModel::new(vec![
        tool_chunk("c1", "update_status", json!({ "status": "Creating note" })),
        tool_chunk(
            "c2",
            "write_file",
            json!({ "path": "notes/hello.txt", "content": "hi from react loop" }),
        ),
        tool_chunk("c3", "read_file", json!({ "path": "notes/hello.txt" })),
        text_chunk("Saved and verified notes/hello.txt"),
    ]);

    let out = run(
        &model,
        &registry,
        user("write a note"),
        &LoopConfig::default(),
        None,
        None,
    )
    .await
    .unwrap();

    assert_eq!(out.steps, 3);
    assert_eq!(out.response.content, "Saved and verified notes/hello.txt");
    assert_eq!(statuses.lock().unwrap().as_slice(), ["Creating note"]);
    let disk = std::fs::read_to_string(tmp.0.join("notes/hello.txt")).unwrap();
    assert_eq!(disk, "hi from react loop");
}
