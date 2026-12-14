use super::*;

#[test]
fn refusals_in_a_row_are_counted_per_run_and_an_allow_resets_them() {
    let run = format!("run-{}", uuid::Uuid::new_v4());
    let other = format!("run-{}", uuid::Uuid::new_v4());
    assert_eq!(count_denial(&run), 1);
    assert_eq!(count_denial(&run), 2);
    assert_eq!(count_denial(&other), 1);
    reset_denials(&run);
    assert_eq!(count_denial(&run), 1);
}

#[test]
fn home_paths_expand_and_others_stay_as_written() {
    let home = Path::new("/home/me");
    assert_eq!(
        expand_home("~/code/app", Some(home)),
        Some(PathBuf::from("/home/me/code/app"))
    );
    assert_eq!(
        expand_home("~", Some(home)),
        Some(PathBuf::from("/home/me"))
    );
    assert_eq!(expand_home("~/x", None), None);
    assert_eq!(expand_home("/srv/x", None), Some(PathBuf::from("/srv/x")));
}

#[test]
fn the_operator_sees_what_is_asked_why_and_any_outside_content() {
    let spec = widen_spec(
        "scout",
        "npm publish",
        &[PathBuf::from("/home/me/code/app")],
        &["registry.example".to_owned()],
        "the operator asked to publish",
        &["web_fetch".to_owned()],
    );
    let text = spec.description.unwrap();
    assert!(text.contains("Write: /home/me/code/app"));
    assert!(text.contains("Reach: registry.example"));
    assert!(text.contains("the operator asked to publish"));
    assert!(text.contains("npm publish"));
    assert!(text.contains("web_fetch"));
    assert_eq!(spec.title, "Let scout widen its sandbox?");
}
