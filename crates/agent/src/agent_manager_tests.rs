use uuid::Uuid;

use super::*;

fn temp_dir() -> PathBuf {
    std::env::temp_dir().join(Uuid::new_v4().to_string())
}

fn sample_template(name: &str) -> AgentTemplate {
    AgentTemplate {
        name: name.to_owned(),
        description: "A test agent".to_owned(),
        system_prompt: "You are a helpful assistant.".to_owned(),
        icon: None,
        tools: None,
        skills: None,
        color: None,
        model: None,
        inbox_enabled: false,
        claim_tags: None,
        temperament: None,
        model_tier: None,
        sandbox_policy: None,
    }
}

#[test]
fn save_rejects_names_colliding_with_desktop_conversation() {
    let dir = temp_dir();
    fs::create_dir_all(&dir).unwrap();
    let manager = AgentManager::new(dir.clone());

    for name in ["desktop", "Desktop"] {
        assert!(
            manager.save(&sample_template(name)).is_err(),
            "{name} must be rejected"
        );
    }
    assert!(manager.save(&sample_template("desktop helper")).is_ok());

    let _ = fs::remove_dir_all(&dir);
}
