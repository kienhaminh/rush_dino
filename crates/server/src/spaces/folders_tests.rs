use super::*;

#[test]
fn space_folders_stay_clear_of_the_runtime_and_user_home() {
    let root = tempfile::tempdir().unwrap();
    let runtime_home = root.path().join("runtime");
    let nested = runtime_home.join("nested");
    let user_home = root.path().join("home");
    let project = user_home.join("project");
    std::fs::create_dir_all(&nested).unwrap();
    std::fs::create_dir_all(&project).unwrap();

    for path in [root.path(), &runtime_home, &nested, &user_home] {
        assert!(
            validate_folder(path.to_str().unwrap(), &runtime_home, Some(&user_home)).is_err(),
            "accepted {path:?}"
        );
    }
    // A parent of the user's home, with the runtime home elsewhere, would open all of home.
    let elsewhere = root.path().join("elsewhere/runtime");
    std::fs::create_dir_all(&elsewhere).unwrap();
    assert!(validate_folder(root.path().to_str().unwrap(), &elsewhere, Some(&user_home)).is_err());
    assert!(validate_folder(".", &runtime_home, Some(&user_home)).is_err());
    assert_eq!(
        validate_folder("~/project", &runtime_home, Some(&user_home)).unwrap(),
        project.canonicalize().unwrap()
    );
}

#[test]
fn browse_folders_lists_subdirs_flags_git_and_protects_homes() {
    let root = tempfile::tempdir().unwrap();
    let runtime_home = root.path().join(".rushdino");
    let user_home = root.path().join("home");
    let git_proj = user_home.join("alpha-repo");
    let plain_proj = user_home.join("beta-folder");
    let hidden_dir = user_home.join(".hidden");
    std::fs::create_dir_all(&runtime_home).unwrap();
    std::fs::create_dir_all(git_proj.join(".git")).unwrap();
    std::fs::create_dir_all(&plain_proj).unwrap();
    std::fs::create_dir_all(&hidden_dir).unwrap();

    let home_listing = browse_folders(None, &runtime_home, Some(&user_home), false).unwrap();
    assert!(!home_listing.can_select_current);
    assert_eq!(home_listing.entries.len(), 2);
    assert_eq!(home_listing.entries[0].name, "alpha-repo");
    assert!(home_listing.entries[0].is_git_repo);
    assert!(home_listing.entries[0].selectable);
    assert_eq!(home_listing.entries[1].name, "beta-folder");
    assert!(!home_listing.entries[1].is_git_repo);
    assert!(home_listing.entries[1].selectable);

    let root_listing = browse_folders(
        Some(root.path().to_str().unwrap()),
        &runtime_home,
        Some(&user_home),
        true,
    )
    .unwrap();
    // Runtime home is omitted; user_home is visible so the user can browse into it,
    // but user_home itself cannot be selected as a project folder.
    assert!(root_listing
        .entries
        .iter()
        .all(|entry| entry.name != ".rushdino"));
    let home_entry = root_listing
        .entries
        .iter()
        .find(|entry| entry.name == "home")
        .unwrap();
    assert!(!home_entry.selectable);
}
