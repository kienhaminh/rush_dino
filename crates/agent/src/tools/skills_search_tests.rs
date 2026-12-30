use std::{fs, sync::Arc};

use rushdino_client_rpc::{DeviceDescriptor, RemoteSkillSummary};
use serde_json::{json, Value};
use tempfile::tempdir;

use crate::{
    runtime_registry::RuntimeRegistry, skill_manager::SkillManager, tool_contract::ToolContext,
    tool_registry::Tool, tools::skills::SkillsTool,
};

fn write_skill(skills_dir: &std::path::Path, description: &str, body: &str) {
    let dir = skills_dir.join("dynamic-skill");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("SKILL.md"),
        format!("---\nname: dynamic-skill\ndescription: {description}\n---\n\n{body}\n"),
    )
    .unwrap();
}

fn skills_from_result(result: &str) -> Value {
    serde_json::from_str(result).unwrap()
}

#[tokio::test]
async fn search_tool_reads_install_and_edit_from_disk_without_returning_instructions() {
    let home = tempdir().unwrap();
    let skills_dir = home.path().join("skills");
    let tool = SkillsTool::new(Arc::new(SkillManager::new(skills_dir.clone())));

    write_skill(
        &skills_dir,
        "Fresh searchable skill",
        "Secret instruction text",
    );
    let first = tool
        .execute(json!({"action":"search","query":"fresh"}))
        .await
        .unwrap();
    let first_json = skills_from_result(&first);
    assert_eq!(first_json["skills"][0]["name"], "dynamic-skill");
    assert_eq!(
        first_json["skills"][0]["description"],
        "Fresh searchable skill"
    );
    assert!(!first.contains("Secret instruction text"));

    write_skill(
        &skills_dir,
        "Edited searchable skill",
        "Updated private instructions",
    );
    let edited = tool
        .execute(json!({"action":"search","query":"edited"}))
        .await
        .unwrap();
    let edited_json = skills_from_result(&edited);
    assert_eq!(
        edited_json["skills"][0]["description"],
        "Edited searchable skill"
    );
    let no_longer_fresh = tool
        .execute(json!({"action":"search","query":"fresh"}))
        .await
        .unwrap();
    assert!(skills_from_result(&no_longer_fresh)["skills"]
        .as_array()
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn substring_matches_cannot_crowd_out_device_skills() {
    let home = tempdir().unwrap();
    let skills_dir = home.path().join("skills");
    write_skill(&skills_dir, "Template builder", "Body");
    let runtimes = Arc::new(RuntimeRegistry::new());
    runtimes.register_device(DeviceDescriptor {
        device_id: "dev-mbp".into(),
        device_name: "MacBook".into(),
        platform: "macos".into(),
        arch: "aarch64".into(),
        capabilities: vec![],
        tools: vec![],
        skills: vec![
            RemoteSkillSummary {
                name: "email".into(),
                description: "Write messages".into(),
            },
            RemoteSkillSummary {
                name: "daily-notes".into(),
                description: "Record ideas".into(),
            },
        ],
        connected_at_unix: 1,
    });
    let tool = SkillsTool::new(Arc::new(SkillManager::new(skills_dir))).with_runtimes(runtimes);
    let ctx = ToolContext {
        desktop_turn: true,
        ..Default::default()
    };
    let response = tool
        .execute_with_context(
            &ctx,
            json!({"action":"search","query":"em Em notes", "limit":1}),
        )
        .await
        .unwrap();
    let result = skills_from_result(&response);
    assert_eq!(result["skills"][0]["name"], "daily-notes");
    assert_eq!(result["skills"][0]["source"], "device:MacBook");
}

#[tokio::test]
async fn search_tool_rejects_out_of_range_limits() {
    let tool = SkillsTool::new(Arc::new(SkillManager::new(
        tempdir().unwrap().path().join("skills"),
    )));
    assert!(tool
        .execute(json!({"action":"search","query":"skill","limit":11}))
        .await
        .is_err());
}

#[tokio::test]
async fn actions_require_their_own_arguments() {
    let dir = tempdir().unwrap();
    let tool = SkillsTool::new(Arc::new(SkillManager::new(dir.path().to_owned())));
    write_skill(dir.path(), "Test", "Instructions");
    for input in [
        json!({"action":"load"}),
        json!({"action":"search"}),
        json!({"action":"load","name":"dynamic-skill","limit":1}),
        json!({"action":"search","query":"dynamic","name":"dynamic-skill"}),
        json!({"action":"search","query":"dynamic","limit":null}),
    ] {
        assert!(tool.execute(input.clone()).await.is_err(), "{input}");
    }
}
