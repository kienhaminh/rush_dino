use std::fs;

use super::*;
use crate::tool_contract::Tool;
use serde_json::{json, Value};

type Check = fn(&str, &Value);
type Files = &'static [(&'static str, &'static str)];

#[tokio::test]
async fn grep_options_shape_the_matches() {
    const RUST_FILES: &[(&str, &str)] = &[
        ("hello.rs", "fn main() {\n    println!(\"hello\");\n}\n"),
        ("lib.rs", "pub fn greet() {\n    println!(\"greet\");\n}\n"),
        ("notes.txt", "no rust here"),
    ];
    let cases: [(&str, Files, Value, Check); 5] = [
        (
            "files mode with a glob",
            RUST_FILES,
            json!({"pattern": "println!", "glob": "*.rs"}),
            |label, parsed| assert_eq!(parsed["count"], 2, "{label}"),
        ),
        (
            "content mode",
            RUST_FILES,
            json!({"pattern": "fn main", "output_mode": "content"}),
            |label, parsed| {
                assert_eq!(parsed["count"], 1, "{label}");
                let first = &parsed["results"][0];
                assert_eq!(first["line"], 1, "{label}");
                assert!(
                    first["text"].as_str().unwrap().contains("fn main"),
                    "{label}"
                );
            },
        ),
        (
            "count mode",
            RUST_FILES,
            json!({"pattern": "println!", "output_mode": "count"}),
            |label, parsed| assert_eq!(parsed["files_matched"], 2, "{label}"),
        ),
        (
            "case insensitive",
            &[("test.txt", "Hello World\nhello world\n")],
            json!({"pattern": "hello", "case_insensitive": true, "output_mode": "content"}),
            |label, parsed| assert_eq!(parsed["count"], 2, "{label}"),
        ),
        (
            "context lines",
            &[("code.rs", "line1\nline2\nMATCH\nline4\nline5\n")],
            // Older calls spelled the keys in camelCase.
            json!({"pattern": "MATCH", "outputMode": "content", "contextLines": 1}),
            |label, parsed| {
                let first = &parsed["results"][0];
                assert_eq!(
                    first["context_before"].as_array().unwrap().len(),
                    1,
                    "{label}"
                );
                assert_eq!(
                    first["context_after"].as_array().unwrap().len(),
                    1,
                    "{label}"
                );
            },
        ),
    ];
    for (label, files, args, check) in cases {
        let dir = tempfile::tempdir().unwrap();
        for (name, content) in files {
            fs::write(dir.path().join(name), content).unwrap();
        }
        let tool = GrepSearchTool::new(dir.path().to_path_buf());
        let result = tool.execute(args).await.unwrap();
        let parsed: Value = serde_json::from_str(&result).unwrap();
        check(label, &parsed);
    }
}

#[tokio::test]
async fn skips_credentials_env_and_runtime_db() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("credentials.toml"), "TOKEN_SECRET=123").unwrap();
    fs::write(dir.path().join(".env"), "TOKEN_SECRET=456").unwrap();
    fs::write(dir.path().join("data.db"), "TOKEN_SECRET=789").unwrap();
    fs::write(dir.path().join("notes.txt"), "TOKEN_SECRET=visible").unwrap();

    let tool = GrepSearchTool::new(dir.path().to_path_buf());
    let result = tool
        .execute(json!({"pattern": "TOKEN_SECRET", "output_mode": "content"}))
        .await
        .unwrap();
    let parsed: Value = serde_json::from_str(&result).unwrap();
    assert_eq!(parsed["count"], 1, "{parsed}");
    assert!(parsed["results"][0]["path"]
        .as_str()
        .unwrap()
        .ends_with("notes.txt"));
}

#[tokio::test]
async fn fenced_grep_rejects_escape_outside_workspace_override() {
    let outside = tempfile::tempdir().unwrap();
    let space = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("secret.txt"), "NEEDLE").unwrap();
    fs::write(space.path().join("inside.txt"), "NEEDLE").unwrap();

    let tool = GrepSearchTool::new(outside.path().to_path_buf());
    let ctx = ToolContext {
        workspace_override: Some(space.path().to_path_buf()),
        space_binding: crate::mission_folders::SpaceBinding::legacy_pinned("m-grep", space.path()),
        ..Default::default()
    };
    let escaped = TypedTool::call(
        &tool,
        &ctx,
        GrepSearchArgs {
            pattern: "NEEDLE".into(),
            path: Some(outside.path().to_string_lossy().into_owned()),
            glob: None,
            case_insensitive: None,
            output_mode: Some(GrepOutputMode::Content),
            context_lines: None,
            max_results: None,
        },
    )
    .await;
    assert!(escaped.is_err());

    let parent_escape = TypedTool::call(
        &tool,
        &ctx,
        GrepSearchArgs {
            pattern: "NEEDLE".into(),
            path: Some("..".into()),
            glob: None,
            case_insensitive: None,
            output_mode: Some(GrepOutputMode::Content),
            context_lines: None,
            max_results: None,
        },
    )
    .await;
    assert!(parent_escape.is_err());
}
