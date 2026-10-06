use super::*;

#[test]
fn legacy_disabled_workflow_capabilities_keep_their_settings() {
    let home = tempfile::tempdir().expect("home");
    let path = home.path().join("config.toml");
    fs::write(
        &path,
        "[capabilities]\ndisabled_tools = [\"plan\", \"shell\", \"planning\"]\ndisabled_skills = [\"plan-orchestration\", \"planning-notes\"]\n",
    )
    .expect("write config");

    let config = AppConfig::load_from_path(&path).expect("load config");

    assert_eq!(
        config.capabilities.disabled_tools,
        ["workflow", "shell", "planning"]
    );
    assert_eq!(
        config.capabilities.disabled_skills,
        ["workflow-orchestration", "planning-notes"]
    );
}
