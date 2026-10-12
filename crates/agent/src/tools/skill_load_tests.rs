use std::{fs, sync::Arc};

use serde_json::json;
use tempfile::tempdir;

use crate::{skill_manager::SkillManager, tool_registry::Tool, tools::skill_load::SkillLoadTool};

#[tokio::test]
async fn load_tool_returns_live_body_path_and_exact_file_hash() {
    let home = tempdir().unwrap();
    let skills_dir = home.path().join("skills");
    let skill_dir = skills_dir.join("dynamic-skill");
    fs::create_dir_all(&skill_dir).unwrap();
    let path = skill_dir.join("SKILL.md");
    let source = "---\nname: dynamic-skill\ndescription: Dynamic test skill\n---\n\nFirst body.\n";
    fs::write(&path, source).unwrap();
    let tool = SkillLoadTool::new(Arc::new(SkillManager::new(skills_dir)));

    let first = tool.execute(json!({"name":"dynamic-skill"})).await.unwrap();
    let first_json: serde_json::Value = serde_json::from_str(&first).unwrap();
    assert_eq!(first_json["instructions"], "First body.");
    assert_eq!(
        first_json["path"],
        path.canonicalize().unwrap().to_string_lossy().as_ref()
    );
    assert_eq!(
        first_json["hash"],
        rushdino_common::digest::sha256_hex(source.as_bytes())
    );

    let edited_source =
        "---\nname: dynamic-skill\ndescription: Dynamic test skill\n---\n\nEdited body.\n";
    fs::write(&path, edited_source).unwrap();
    let edited = tool.execute(json!({"name":"dynamic-skill"})).await.unwrap();
    let edited_json: serde_json::Value = serde_json::from_str(&edited).unwrap();
    assert_eq!(edited_json["instructions"], "Edited body.");
    assert_ne!(edited_json["hash"], first_json["hash"]);
}
