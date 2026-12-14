use super::*;

#[test]
fn core_skill_is_seeded_offline_and_user_edits_are_preserved() {
    let home = tempfile::tempdir().unwrap();
    let skills_dir = home.path().join("skills");
    std::fs::create_dir_all(&skills_dir).unwrap();
    let retired = skills_dir.join("plan-orchestration/SKILL.md");
    let retired_content = "old managed Plan skill";
    std::fs::create_dir_all(retired.parent().unwrap()).unwrap();
    std::fs::write(&retired, retired_content).unwrap();
    let mut manifest = BundledManifest {
        version: "old".to_owned(),
        ..Default::default()
    };
    manifest.files.insert(
        "plan-orchestration/SKILL.md".to_owned(),
        sha256_hex(retired_content.as_bytes()),
    );
    for path in RETIRED_SKILL_PATHS
        .iter()
        .filter(|p| p.starts_with("avatar/"))
    {
        let file = skills_dir.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, retired_content).unwrap();
        manifest
            .files
            .insert((*path).to_owned(), sha256_hex(retired_content.as_bytes()));
    }
    let custom_avatar = skills_dir.join("avatar/references/motion.md");
    std::fs::write(&custom_avatar, "custom animation guidance").unwrap();
    let untracked_avatar = skills_dir.join("avatar/custom.json");
    std::fs::write(&untracked_avatar, "{}").unwrap();
    manifest.save(&skills_dir).unwrap();

    ensure_bundled_core_skills(home.path()).unwrap();
    assert!(!retired.exists(), "the previous managed skill is retired");
    assert!(!skills_dir.join("avatar/SKILL.md").exists());
    assert!(!skills_dir.join("avatar/scripts/anatomy_check.mjs").exists());
    assert_eq!(
        std::fs::read_to_string(custom_avatar).unwrap(),
        "custom animation guidance"
    );
    assert!(untracked_avatar.exists());

    let skill_path = home.path().join("skills").join("cli-delegation/SKILL.md");
    assert_eq!(
        std::fs::read_to_string(&skill_path).unwrap(),
        include_str!("skills/cli-delegation/SKILL.md")
    );

    let visual_path = skills_dir.join("visual-design/SKILL.md");
    let visual = std::fs::read_to_string(&visual_path).unwrap();
    assert_eq!(visual, include_str!("skills/visual-design/SKILL.md"));
    let document = crate::skill_format::parse_installed("visual-design", &visual).unwrap();
    assert!(document.frontmatter.description.contains("review"));
    assert!(crate::skills::is_bundled("visual-design"));

    let customized = "---\nname: cli-delegation\ndescription: local\n---\ncustom";
    std::fs::write(&skill_path, customized).unwrap();
    ensure_bundled_core_skills(home.path()).unwrap();
    assert_eq!(std::fs::read_to_string(skill_path).unwrap(), customized);
}
