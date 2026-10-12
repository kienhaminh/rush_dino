use std::{fs, sync::Arc};

use serde_json::{json, Value};
use tempfile::tempdir;

use crate::{
    skill_manager::SkillManager, tool_registry::Tool, tools::skill_search::SkillSearchTool,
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
    let tool = SkillSearchTool::new(Arc::new(SkillManager::new(skills_dir.clone())));

    write_skill(
        &skills_dir,
        "Fresh searchable skill",
        "Secret instruction text",
    );
    let first = tool.execute(json!({"query":"fresh"})).await.unwrap();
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
    let edited = tool.execute(json!({"query":"edited"})).await.unwrap();
    let edited_json = skills_from_result(&edited);
    assert_eq!(
        edited_json["skills"][0]["description"],
        "Edited searchable skill"
    );
    let no_longer_fresh = tool.execute(json!({"query":"fresh"})).await.unwrap();
    assert!(skills_from_result(&no_longer_fresh)["skills"]
        .as_array()
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn search_tool_rejects_out_of_range_limits() {
    let tool = SkillSearchTool::new(Arc::new(SkillManager::new(
        tempdir().unwrap().path().join("skills"),
    )));
    assert!(tool
        .execute(json!({"query":"skill","limit":11}))
        .await
        .is_err());
}
