use super::*;

#[test]
fn settings_keep_what_this_server_has_and_take_what_it_lacks() {
    let live = r#"
host = "0.0.0.0"
port = 2222
[security]
trusted_proxies = ["10.0.0.1/32"]

[[profiles]]
id = "here"
name = "Kept name"
provider_kind = "openai"
auth_method = "api_key"

[[mcp_servers]]
name = "drive"
url = "https://drive.example/mcp"

[agent]
thinking_level = "low"
"#;
    let incoming = r#"
host = "127.0.0.1"
[security]
trusted_proxies = ["10.0.0.2/32"]

[[profiles]]
id = "here"
name = "Other name"
provider_kind = "openai"
auth_method = "api_key"

[[profiles]]
id = "there"
name = "From the bundle"
provider_kind = "anthropic"
auth_method = "api_key"

[[mcp_servers]]
name = "gmail"
url = "https://gmail.example/mcp"

[agent]
thinking_level = "high"
acknowledge_tool_work = false

[dreaming]
scheduled = false
"#;
    let (merged, filled) = merge_config(live, incoming).unwrap();
    let merged: toml::Table = merged.parse().unwrap();
    assert_eq!(merged["host"].as_str(), Some("0.0.0.0"));
    assert_eq!(merged["port"].as_integer(), Some(2222));
    assert_eq!(
        merged["security"]["trusted_proxies"]
            .as_array()
            .unwrap()
            .len(),
        1,
        "a list stays this server's"
    );
    let profiles = merged["profiles"].as_array().unwrap();
    assert_eq!(profiles.len(), 2);
    assert_eq!(profiles[0]["name"].as_str(), Some("Kept name"));
    assert_eq!(profiles[1]["id"].as_str(), Some("there"));
    assert_eq!(merged["mcp_servers"].as_array().unwrap().len(), 2);
    assert_eq!(merged["agent"]["thinking_level"].as_str(), Some("low"));
    assert_eq!(
        merged["agent"]["acknowledge_tool_work"].as_bool(),
        Some(false)
    );
    assert_eq!(merged["dreaming"]["scheduled"].as_bool(), Some(false));
    let mut filled = filled;
    filled.sort();
    assert_eq!(
        filled,
        vec![
            "agent.acknowledge_tool_work",
            "dreaming.scheduled",
            "mcp_servers \"gmail\"",
            "profiles \"there\"",
        ]
    );
}

#[test]
fn settings_the_bundle_only_writes_out_as_defaults_are_not_filled_in() {
    let defaults = rushdino_common::AppConfig::default();
    let incoming = format!(
        "[compaction]\ntarget_tokens = 12345\n\n[dreaming]\nscheduled = {}\n",
        defaults.dreaming.scheduled
    );
    let (merged, filled) = merge_config("port = 2222\n", &incoming).unwrap();
    let merged: toml::Table = merged.parse().unwrap();
    assert_eq!(filled, vec!["compaction.target_tokens"]);
    assert!(merged.get("dreaming").is_none());
    assert_eq!(
        merged["compaction"]["target_tokens"].as_integer(),
        Some(12345)
    );
}

#[test]
fn secrets_fill_only_what_this_server_lacks_entry_by_entry() {
    let live = r#"
api_secret = "this-server"
gemini_api_key = ""

[profiles.here]
api_key = "kept"

[telegram_bot_tokens]
"#;
    let incoming = r#"
api_secret = "the-bundle"
gemini_api_key = "g-key"
tinyfish_api_key = "tf-key"

[profiles.here]
api_key = "other"
access_token = "would-mix"

[profiles.there]
access_token = "tok"
refresh_token = "ref"

[telegram_bot_tokens]
scout = "123:abc"
"#;
    let (merged, filled) = merge_credentials(live, incoming).unwrap();
    let merged: toml::Table = merged.parse().unwrap();
    assert_eq!(merged["api_secret"].as_str(), Some("this-server"));
    assert_eq!(merged["profiles"]["here"]["api_key"].as_str(), Some("kept"));
    assert!(
        merged["profiles"]["here"].get("access_token").is_none(),
        "a sign-in is taken whole or not at all"
    );
    assert_eq!(
        merged["profiles"]["there"]["refresh_token"].as_str(),
        Some("ref")
    );
    assert_eq!(merged["gemini_api_key"].as_str(), Some("g-key"));
    assert_eq!(merged["tinyfish_api_key"].as_str(), Some("tf-key"));
    assert_eq!(
        merged["telegram_bot_tokens"]["scout"].as_str(),
        Some("123:abc")
    );
    let mut filled = filled;
    filled.sort();
    assert_eq!(
        filled,
        vec![
            "gemini_api_key",
            "profiles.there",
            "telegram_bot_tokens.scout",
            "tinyfish_api_key",
        ]
    );
    // It still reads as the server's secrets.
    let _: rushdino_common::CredentialsConfig =
        toml::from_str(&toml::to_string(&merged).unwrap()).unwrap();
}

fn write(root: &Path, rel: &str, content: &str) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

#[test]
fn files_this_server_lacks_move_in_and_its_own_stay() {
    let dir = tempfile::tempdir().unwrap();
    let (staged, home) = (dir.path().join("staged"), dir.path().join("home"));
    write(&staged, "agents/writer/notes.md", "bundle's new file");
    write(&staged, "agents/scout/MEMORY.md", "a bot this server lacks");
    write(&staged, "work/plan.md", "bundle's plan");
    write(&staged, "skills/custom/SKILL.md", "a skill");
    write(&home, "agents/writer/style.md", "this server's");
    write(&home, "work/plan.md", "this server's plan");

    let log_path = dir.path().join("files.log");
    let mut log = MoveLog::create(&log_path, &staged, &home).unwrap();
    let merged = merge_files(&staged, &home, &mut log).unwrap();
    assert_eq!(merged, FilesMerge { added: 3, kept: 1 });
    assert_eq!(
        std::fs::read_to_string(home.join("work/plan.md")).unwrap(),
        "this server's plan"
    );
    assert_eq!(
        std::fs::read_to_string(home.join("agents/writer/notes.md")).unwrap(),
        "bundle's new file"
    );
    assert!(home.join("agents/writer/style.md").is_file());
    assert!(home.join("agents/scout/MEMORY.md").is_file());
    assert!(home.join("skills/custom/SKILL.md").is_file());
    // A folder this server lacks moves whole, as one entry.
    assert_eq!(
        logged(&log_path).unwrap(),
        vec!["agents/scout", "agents/writer/notes.md", "skills"]
    );
}

#[test]
fn a_log_cut_short_names_only_the_moves_it_finished() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("files.log");
    std::fs::write(&path, "\"agents/a\"\n\"work/b\"\n\"work/c").unwrap();
    assert_eq!(logged(&path).unwrap(), vec!["agents/a", "work/b"]);
    assert!(logged(&dir.path().join("none.log")).unwrap().is_empty());
}

#[test]
fn plugins_merge_as_whole_packages() {
    let dir = tempfile::tempdir().unwrap();
    let (staged, home) = (dir.path().join("staged"), dir.path().join("home"));
    write(&home, "plugins/local/plugin.json", "installed");
    write(&staged, "plugins/local/plugin.json", "other");
    write(
        &staged,
        "plugins/local/skills/extra/SKILL.md",
        "other skill",
    );
    write(&staged, "plugins/new/plugin.json", "new");
    let log_path = dir.path().join("files.log");
    let mut log = MoveLog::create(&log_path, &staged, &home).unwrap();
    assert_eq!(
        merge_files(&staged, &home, &mut log).unwrap(),
        FilesMerge { added: 1, kept: 2 }
    );
    assert_eq!(
        std::fs::read_to_string(home.join("plugins/local/plugin.json")).unwrap(),
        "installed"
    );
    assert!(!home.join("plugins/local/skills").exists());
    assert_eq!(logged(&log_path).unwrap(), vec!["plugins/new"]);
}
