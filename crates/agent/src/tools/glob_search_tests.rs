use super::*;
use crate::tool_contract::Tool;
use rushdino_security::glob::glob_matches;
use serde_json::{json, Value};

#[test]
fn glob_syntax_patterns() {
    let cases = [
        ("*.rs", "main.rs", true),
        ("*.rs", "src/main.rs", false),
        ("**/*.rs", "main.rs", true),
        ("**/*.rs", "src/main.rs", true),
        ("**/*.rs", "a/b/c/main.rs", true),
        ("**/*.rs", "main.ts", false),
        ("*.{ts,tsx}", "app.ts", true),
        ("*.{ts,tsx}", "app.tsx", true),
        ("*.{ts,tsx}", "app.js", false),
        ("[abc].txt", "a.txt", true),
        ("[abc].txt", "d.txt", false),
        ("?.txt", "a.txt", true),
        ("?.txt", "ab.txt", false),
        ("src/**/*.ts", "src/app.ts", true),
        ("src/**/*.ts", "src/components/App.ts", true),
        ("src/**/*.ts", "lib/app.ts", false),
    ];

    for (pattern, path, expected) in cases {
        assert_eq!(
            glob_matches(pattern, path),
            expected,
            "pattern {pattern:?}, path {path:?}"
        );
    }
}

#[tokio::test]
async fn finds_files_in_temp_dir() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("main.rs"), "fn main() {}").unwrap();
    std::fs::write(src.join("lib.rs"), "pub mod foo;").unwrap();
    std::fs::write(dir.path().join("readme.md"), "# README").unwrap();

    let tool = GlobSearchTool::new(dir.path().to_path_buf());
    let result = tool.execute(json!({"pattern": "**/*.rs"})).await.unwrap();

    let parsed: Value = serde_json::from_str(&result).unwrap();
    assert_eq!(parsed["total"], 2);
    let files = parsed["files"].as_array().unwrap();
    assert!(files.iter().all(|f| f.as_str().unwrap().ends_with(".rs")));
}

#[tokio::test]
async fn respects_limit() {
    let dir = tempfile::tempdir().unwrap();
    for i in 0..10 {
        std::fs::write(dir.path().join(format!("file{i}.txt")), "content").unwrap();
    }

    let tool = GlobSearchTool::new(dir.path().to_path_buf());
    let result = tool
        .execute(json!({"pattern": "*.txt", "limit": 3}))
        .await
        .unwrap();

    let parsed: Value = serde_json::from_str(&result).unwrap();
    assert_eq!(parsed["total"], 10);
    assert_eq!(parsed["showing"], 3);
    assert!(parsed["truncated"].as_bool().unwrap());
    assert_eq!(parsed["files"].as_array().unwrap().len(), 3);
}

#[tokio::test]
async fn skips_credentials_env_and_runtime_db() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("credentials.toml"), "secret").unwrap();
    std::fs::write(dir.path().join(".env.local"), "secret").unwrap();
    std::fs::write(dir.path().join("data.db"), "sqlite").unwrap();
    std::fs::write(dir.path().join("notes.txt"), "ok").unwrap();

    let tool = GlobSearchTool::new(dir.path().to_path_buf());
    let result = tool.execute(json!({"pattern": "**/*"})).await.unwrap();
    let parsed: Value = serde_json::from_str(&result).unwrap();
    assert_eq!(parsed["total"], 1, "{parsed}");
    let files = parsed["files"].as_array().unwrap();
    assert_eq!(files.len(), 1);
    assert!(files[0].as_str().unwrap().ends_with("notes.txt"));
}

#[tokio::test]
async fn client_search_requires_an_explicit_root_before_dispatch() {
    use crate::tools::grep_search::GrepSearchTool;

    let dir = tempfile::tempdir().unwrap();
    let glob = GlobSearchTool::new(dir.path().into());
    let grep = GrepSearchTool::new(dir.path().into());
    for tool in [&glob as &dyn Tool, &grep] {
        for args in [
            json!({"target":"client","pattern":"foo"}),
            json!({"target":"client","pattern":"foo","path":"   "}),
        ] {
            let err = tool.execute(args).await.unwrap_err().to_string();
            assert!(err.contains("explicit path"), "{err}");
        }
    }
}
