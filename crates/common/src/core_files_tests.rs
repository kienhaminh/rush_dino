use super::*;

#[test]
fn identity_files_have_limits_and_others_do_not() {
    assert_eq!(prompt_limit("AGENTS.md"), Some(8_000));
    assert_eq!(prompt_limit("SOUL.md"), Some(4_000));
    assert_eq!(prompt_limit("IDENTITY.md"), Some(2_000));
    assert_eq!(prompt_limit("USER.md"), Some(4_000));
    assert_eq!(prompt_limit("MEMORY.md"), None);
}

#[test]
fn a_write_over_the_limit_is_refused_with_both_sizes() {
    let content = "ý".repeat(2_001);
    let error = check_size("IDENTITY.md", &content).unwrap_err().to_string();
    assert!(error.contains("IDENTITY.md"), "{error}");
    assert!(error.contains("2001"), "{error}");
    assert!(error.contains("2000"), "{error}");
    assert!(check_size("IDENTITY.md", &"ý".repeat(2_000)).is_ok());
    assert!(check_size("MEMORY.md", &"x".repeat(100_000)).is_ok());
}

#[test]
fn a_hand_edited_file_over_the_limit_is_cut_on_a_char_boundary_and_marked() {
    let fitted = fit("IDENTITY.md", &"đ".repeat(3_000));
    assert!(fitted.starts_with(&"đ".repeat(2_000)));
    assert!(fitted.contains("IDENTITY.md is cut at 2000 characters"));
    assert_eq!(fit("IDENTITY.md", "short"), "short");
}

#[test]
fn the_bundled_templates_fit_their_limits() {
    for (name, template) in [
        ("AGENTS.md", crate::templates::AGENTS_MD),
        ("SOUL.md", crate::templates::SOUL_MD),
        ("IDENTITY.md", crate::templates::IDENTITY_MD),
        ("USER.md", crate::templates::USER_MD),
    ] {
        check_size(name, crate::templates::get_template(template)).unwrap();
    }
}
