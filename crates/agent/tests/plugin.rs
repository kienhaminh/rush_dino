use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use async_trait::async_trait;
use rushdino_agent::{
    plugin::{PluginContext, PluginManager, format_skills_block},
    react_loop::{ToolExecutor, ToolOutput},
    tool_registry::{Tool, ToolRegistry},
    tools::{BasicToolsConfig, PluginTool, SkillsTool, basic_registry},
};
use rushdino_common::{db, models::ToolCall};
use serde_json::{Value, json};
use uuid::Uuid;

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let path = std::env::temp_dir().join(format!("rushdino-plugin-{label}-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct DummyDesignTool;

#[async_trait]
impl Tool for DummyDesignTool {
    fn name(&self) -> &str {
        "design_preview"
    }

    fn description(&self) -> &str {
        "Render a design preview"
    }

    fn parameters(&self) -> Value {
        json!({ "type": "object", "properties": {} })
    }

    async fn execute(&self, _args: Value) -> ToolOutput {
        ToolOutput::ok("rendered")
    }
}

fn register_design_tools(registry: &mut ToolRegistry, _ctx: &PluginContext) {
    registry.register(Arc::new(DummyDesignTool));
}

#[tokio::test]
async fn builtin_plugins_default_state_and_toggling_gates_skills_and_tools() {
    let dir = TempDir::new("toggle");
    let pool = db::open_pool("sqlite::memory:").await.unwrap();
    let manager = PluginManager::new(
        pool.clone(),
        dir.path().join("skills"),
        dir.path().join("plugins"),
    )
    .await
    .unwrap();
    manager.attach_tools("design", register_design_tools);

    // Fresh DB: `browser` and `computer-use` are default-enabled; opt-in built-ins (e.g. `design`) start disabled.
    let plugins = manager.list_plugins().await.unwrap();
    let design = plugins
        .iter()
        .find(|p| p.id == "design")
        .expect("design plugin");
    assert_eq!(design.source, "builtin");
    assert!(!design.default_enabled);
    assert!(!design.installed);
    assert!(!design.enabled);

    for id in ["browser", "computer-use"] {
        let p = plugins
            .iter()
            .find(|p| p.id == id)
            .unwrap_or_else(|| panic!("missing default-enabled plugin {id}"));
        assert!(p.default_enabled && p.installed && p.enabled, "{id}");
    }
    assert!(
        plugins
            .iter()
            .filter(|p| !p.default_enabled)
            .all(|p| !p.installed && !p.enabled)
    );

    let initial_skills = manager.list_skills().await.unwrap();
    assert!(
        initial_skills
            .iter()
            .any(|s| s.name == "skill-creator" && s.plugin_id.is_none())
    );
    assert!(
        initial_skills
            .iter()
            .any(|s| s.name == "browser-workflows" && s.plugin_id.as_deref() == Some("browser"))
    );
    assert!(
        initial_skills
            .iter()
            .any(|s| s.name == "computer-use" && s.plugin_id.as_deref() == Some("computer-use"))
    );
    assert!(initial_skills.iter().all(|s| s.name != "visual-design"));

    // Explicitly disabling a default-enabled plugin persists across reopening `PluginManager`.
    let disabled_browser = manager.set_enabled("browser", false).await.unwrap();
    assert!(disabled_browser.installed && !disabled_browser.enabled);
    let reopened = PluginManager::new(
        pool.clone(),
        dir.path().join("skills"),
        dir.path().join("plugins"),
    )
    .await
    .unwrap();
    let reopened_browser = reopened
        .list_plugins()
        .await
        .unwrap()
        .into_iter()
        .find(|p| p.id == "browser")
        .unwrap();
    assert!(!reopened_browser.enabled);
    assert!(
        reopened
            .list_skills()
            .await
            .unwrap()
            .iter()
            .all(|s| s.name != "browser-workflows")
    );

    // Without enabling `design`, its tools are NOT registered into a turn's ToolRegistry.
    let mut reg_off = ToolRegistry::new();
    let ctx = PluginContext::new(dir.path().to_path_buf(), "main");
    manager
        .register_enabled_tools(&mut reg_off, &ctx)
        .await
        .unwrap();
    assert!(reg_off.definitions().is_empty());

    // Installing `design` enables both its skills and its attached Rust tools.
    let installed = manager.install("design").await.unwrap();
    assert!(installed.installed && installed.enabled);

    let active_skills = manager.list_skills().await.unwrap();
    assert!(
        active_skills
            .iter()
            .any(|s| s.name == "visual-design" && s.plugin_id.as_deref() == Some("design"))
    );
    let block = format_skills_block(&active_skills).unwrap();
    assert!(block.contains("[Available skills]"));
    assert!(block.contains("visual-design"));

    let mut reg_on = ToolRegistry::new();
    manager
        .register_enabled_tools(&mut reg_on, &ctx)
        .await
        .unwrap();
    assert!(
        reg_on
            .definitions()
            .iter()
            .any(|d| d.name == "design_preview")
    );

    // Disabling `design` immediately hides both its skills and its tools (core & default-enabled remain).
    let disabled = manager.set_enabled("design", false).await.unwrap();
    assert!(disabled.installed && !disabled.enabled);
    assert!(
        manager
            .list_skills()
            .await
            .unwrap()
            .iter()
            .all(|s| s.plugin_id.as_deref() != Some("design"))
    );

    let mut reg_after = ToolRegistry::new();
    manager
        .register_enabled_tools(&mut reg_after, &ctx)
        .await
        .unwrap();
    assert!(reg_after.definitions().is_empty());

    // Uninstalling removes the DB record completely.
    manager.uninstall("design").await.unwrap();
    let after_remove = manager.list_plugins().await.unwrap();
    assert!(
        !after_remove
            .iter()
            .find(|p| p.id == "design")
            .unwrap()
            .installed
    );
}

#[tokio::test]
async fn skills_tool_lists_searches_loads_references_saves_and_protects_builtins() {
    let dir = TempDir::new("toggle");
    let skills_dir = dir.path().join("skills");
    let custom_dir = skills_dir.join("release-checklist");
    std::fs::create_dir_all(custom_dir.join("references")).unwrap();
    std::fs::write(
        custom_dir.join("SKILL.md"),
        "---\nname: release-checklist\ndescription: Verify release readiness.\nmetadata:\n  category: ops\n  tags: release, checklist\n---\n\n# Release Checklist\nFollow references/checklist.md.\n",
    )
    .unwrap();
    std::fs::write(
        custom_dir.join("references/checklist.md"),
        "Verify frontmatter and search.",
    )
    .unwrap();

    let pool = db::open_pool("sqlite::memory:").await.unwrap();
    let manager = PluginManager::new(pool, skills_dir, dir.path().join("plugins"))
        .await
        .unwrap();
    manager.install("design").await.unwrap();

    let registry = basic_registry(
        BasicToolsConfig::new(dir.path()).with_skills(SkillsTool::new(manager.clone())),
    );
    assert!(registry.definitions().iter().any(|d| d.name == "skills"));

    // Search matches Vietnamese tag on the embedded built-in core skill without any disk copy.
    let search_out = registry
        .execute(&ToolCall {
            id: "c1".into(),
            name: "skills".into(),
            arguments: json!({ "action": "search", "query": "tạo skill" }),
        })
        .await;
    assert!(!search_out.is_error, "{}", search_out.content);
    assert!(search_out.content.contains("skill-creator"));

    // Load reads embedded core skill SKILL.md directly from the binary.
    let core_out = registry
        .execute(&ToolCall {
            id: "c1b".into(),
            name: "skills".into(),
            arguments: json!({ "action": "load", "name": "skill-creator" }),
        })
        .await;
    assert!(!core_out.is_error, "{}", core_out.content);
    assert!(core_out.content.contains("Create or update a skill"));

    // Load reads disk user skill relative references/ file, while rejecting path traversal.
    let load_out = registry
        .execute(&ToolCall {
            id: "c2".into(),
            name: "skills".into(),
            arguments: json!({ "action": "load", "name": "release-checklist", "file": "references/checklist.md" }),
        })
        .await;
    assert!(!load_out.is_error, "{}", load_out.content);
    assert!(load_out.content.contains("Verify frontmatter"));

    let traversal = registry
        .execute(&ToolCall {
            id: "c3".into(),
            name: "skills".into(),
            arguments: json!({ "action": "load", "name": "release-checklist", "file": "../secret.txt" }),
        })
        .await;
    assert!(traversal.is_error);

    // Load reads an embedded skill from an enabled built-in plugin (`design`).
    let plugin_skill = registry
        .execute(&ToolCall {
            id: "c4".into(),
            name: "skills".into(),
            arguments: json!({ "action": "load", "name": "visual-design" }),
        })
        .await;
    assert!(!plugin_skill.is_error, "{}", plugin_skill.content);
    assert!(!plugin_skill.content.trim().is_empty());

    // Save + load + delete a user skill, while refusing to overwrite/delete built-in or plugin skills.
    let saved = registry
        .execute(&ToolCall {
            id: "c5".into(),
            name: "skills".into(),
            arguments: json!({
                "action": "save",
                "name": "release-notes",
                "description": "Draft clean release notes from git log.",
                "instructions": "Group changes into Features and Fixes.",
                "tags": "release, changelog"
            }),
        })
        .await;
    assert!(!saved.is_error, "{}", saved.content);

    let overwrite_builtin = registry
        .execute(&ToolCall {
            id: "c6".into(),
            name: "skills".into(),
            arguments: json!({
                "action": "save",
                "name": "skill-creator",
                "description": "Hijack",
                "instructions": "Nope"
            }),
        })
        .await;
    assert!(overwrite_builtin.is_error);

    let delete_plugin_skill = registry
        .execute(&ToolCall {
            id: "c7".into(),
            name: "skills".into(),
            arguments: json!({ "action": "delete", "name": "visual-design" }),
        })
        .await;
    assert!(delete_plugin_skill.is_error);

    let deleted_user = registry
        .execute(&ToolCall {
            id: "c8".into(),
            name: "skills".into(),
            arguments: json!({ "action": "delete", "name": "release-notes" }),
        })
        .await;
    assert!(!deleted_user.is_error, "{}", deleted_user.content);
}

#[tokio::test]
async fn local_user_plugins_are_discovered_and_toggleable_without_rust_code() {
    let dir = TempDir::new("toggle");
    let local_plugin = dir.path().join("plugins").join("finance");
    std::fs::create_dir_all(local_plugin.join("skills/budget-review")).unwrap();
    std::fs::write(
        local_plugin.join("plugin.json"),
        r#"{
            "id": "finance",
            "name": "Finance",
            "version": "1.0.0",
            "description": "Personal finance helpers.",
            "category": "finance",
            "skills": ["budget-review"]
        }"#,
    )
    .unwrap();
    std::fs::write(
        local_plugin.join("skills/budget-review/SKILL.md"),
        "---\nname: budget-review\ndescription: Review monthly spending.\n---\n\nCheck recurring costs.\n",
    )
    .unwrap();

    let pool = db::open_pool("sqlite::memory:").await.unwrap();
    let manager = PluginManager::new(pool, dir.path().join("skills"), dir.path().join("plugins"))
        .await
        .unwrap();

    let list = manager.list_plugins().await.unwrap();
    let finance = list
        .iter()
        .find(|p| p.id == "finance")
        .expect("local finance plugin");
    assert_eq!(finance.source, "local");
    assert!(!finance.built_in);
    assert!(!finance.enabled);

    manager.install("finance").await.unwrap();
    let loaded = manager.load_skill("budget-review", None).await.unwrap();
    assert!(loaded.contains("Check recurring costs."));
}

#[tokio::test]
async fn plugin_gateway_tool_lists_describes_calls_and_enforces_enabled_state() {
    let dir = TempDir::new("gateway");
    let pool = db::open_pool("sqlite::memory:").await.unwrap();
    let manager = PluginManager::new(pool, dir.path().join("skills"), dir.path().join("plugins"))
        .await
        .unwrap();
    manager.attach_tools("design", register_design_tools);

    let ctx = PluginContext::new(dir.path().to_path_buf(), "main");
    let registry = basic_registry(
        BasicToolsConfig::new(dir.path()).with_plugin(PluginTool::new(manager.clone(), ctx)),
    );
    // Top-level tool menu always exposes the single fixed `plugin` gateway, never `design_preview`.
    assert!(registry.definitions().iter().any(|d| d.name == "plugin"));
    assert!(
        registry
            .definitions()
            .iter()
            .all(|d| d.name != "design_preview")
    );

    // While `design` is disabled, describe & call refuse cleanly.
    let disabled_call = registry
        .execute(&ToolCall {
            id: "p1".into(),
            name: "plugin".into(),
            arguments: json!({ "action": "call", "tool": "design_preview" }),
        })
        .await;
    assert!(disabled_call.is_error);

    // Enable `design` mid-flight without rebuilding `registry`!
    manager.install("design").await.unwrap();

    let listed = registry
        .execute(&ToolCall {
            id: "p2".into(),
            name: "plugin".into(),
            arguments: json!({ "action": "list" }),
        })
        .await;
    assert!(!listed.is_error, "{}", listed.content);
    assert!(listed.content.contains("design"));
    assert!(listed.content.contains("design_preview"));
    assert!(listed.content.contains("visual-design"));

    let described = registry
        .execute(&ToolCall {
            id: "p3".into(),
            name: "plugin".into(),
            arguments: json!({ "action": "describe", "tool": "design_preview" }),
        })
        .await;
    assert!(!described.is_error, "{}", described.content);
    assert!(described.content.contains("Render a design preview"));

    let called = registry
        .execute(&ToolCall {
            id: "p4".into(),
            name: "plugin".into(),
            arguments: json!({ "action": "call", "tool": "design_preview", "arguments": {} }),
        })
        .await;
    assert!(!called.is_error, "{}", called.content);
    assert_eq!(called.content, "rendered");

    // Disable `design` again -> immediate enforcement without changing `registry`.
    manager.set_enabled("design", false).await.unwrap();
    let blocked = registry
        .execute(&ToolCall {
            id: "p5".into(),
            name: "plugin".into(),
            arguments: json!({ "action": "call", "tool": "design_preview" }),
        })
        .await;
    assert!(blocked.is_error);
}

#[tokio::test]
async fn all_builtin_core_skills_and_plugins_load_and_reject_invalid_local_plugins() {
    let dir = TempDir::new("audit");
    // Place an invalid local plugin (id != folder) and a collision with built-in `design`.
    let bad_dir = dir.path().join("plugins/wrong-folder");
    std::fs::create_dir_all(&bad_dir).unwrap();
    std::fs::write(
        bad_dir.join("plugin.json"),
        r#"{"id":"other-id","name":"Bad","version":"1.0.0"}"#,
    )
    .unwrap();
    let shadow_dir = dir.path().join("plugins/design");
    std::fs::create_dir_all(&shadow_dir).unwrap();
    std::fs::write(
        shadow_dir.join("plugin.json"),
        r#"{"id":"design","name":"Shadow","version":"9.9.9"}"#,
    )
    .unwrap();

    let pool = db::open_pool("sqlite::memory:").await.unwrap();
    let manager = PluginManager::new(pool, dir.path().join("skills"), dir.path().join("plugins"))
        .await
        .unwrap();

    // Every embedded core skill loads cleanly out of the binary without any disk files.
    let core_skills: Vec<_> = manager
        .list_skills()
        .await
        .unwrap()
        .into_iter()
        .filter(|s| s.plugin_id.is_none())
        .collect();
    assert!(core_skills.len() >= 3);
    for core in &core_skills {
        assert!(core.is_built_in && core.plugin_id.is_none());
        assert!(!core.description.trim().is_empty(), "{}", core.name);
        let raw = manager.load_skill(&core.name, None).await.unwrap();
        assert!(!raw.trim().is_empty(), "{}", core.name);
    }

    // Invalid local plugins and built-in ID collisions are ignored.
    let plugins = manager.list_plugins().await.unwrap();
    assert!(plugins.iter().all(|p| p.id != "other-id"));
    assert_eq!(
        plugins.iter().find(|p| p.id == "design").unwrap().source,
        "builtin"
    );

    // Every built-in plugin installs cleanly and every declared skill + reference loads cleanly.
    for plugin in plugins.iter().filter(|p| p.built_in) {
        let expected_default = matches!(plugin.id.as_str(), "browser" | "computer-use");
        assert_eq!(plugin.default_enabled, expected_default, "{}", plugin.id);
        assert_eq!(plugin.enabled, expected_default, "{}", plugin.id);
        manager.install(&plugin.id).await.unwrap();
        let active = manager.list_skills().await.unwrap();
        for skill_name in &plugin.skills {
            let rec = active
                .iter()
                .find(|s| s.name == *skill_name && s.plugin_id.as_deref() == Some(&plugin.id))
                .unwrap_or_else(|| panic!("missing skill {skill_name} for plugin {}", plugin.id));
            assert!(!rec.description.trim().is_empty(), "{skill_name}");
            let body = manager.load_skill(skill_name, None).await.unwrap();
            assert!(!body.trim().is_empty(), "{skill_name}");
            for reference in &rec.references {
                let ref_body = manager
                    .load_skill(skill_name, Some(reference))
                    .await
                    .unwrap();
                assert!(!ref_body.trim().is_empty(), "{skill_name}/{reference}");
            }
        }
        manager.uninstall(&plugin.id).await.unwrap();
    }
}
