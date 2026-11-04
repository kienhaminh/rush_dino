use super::check_definition;

fn ok(title: &str, request: &str, criteria: &[&str]) -> bool {
    let criteria: Vec<String> = criteria.iter().map(|c| (*c).to_owned()).collect();
    check_definition(title, request, &criteria).is_ok()
}

#[test]
fn a_brief_definition_passes() {
    assert!(ok(
        "Release notes 0.9.2",
        "Viết release notes 0.9.2 cho người dùng, từ các PR đã merge.",
        &["Mỗi breaking change có bước migration"],
    ));
}

#[test]
fn bounds_count_characters_not_bytes() {
    assert!(ok(&"ệ".repeat(80), &"ệ".repeat(500), &[&"ệ".repeat(160)]));
    assert!(!ok(&"a".repeat(81), "r", &["c"]));
    assert!(!ok("t", &"a".repeat(501), &["c"]));
    assert!(!ok("t", "r", &[&"a".repeat(161)]));
}

#[test]
fn criteria_are_one_to_five_single_lines() {
    assert!(!ok("t", "r", &[]));
    assert!(!ok("t", "r", &["a", "b", "c", "d", "e", "f"]));
    assert!(!ok("t", "r", &["first line\nsecond line"]));
}

#[test]
fn the_refusal_states_the_rule() {
    let err = check_definition("t", &"a".repeat(501), &["c".into()]).unwrap_err();
    assert!(err.to_string().contains("500 characters"));
}
