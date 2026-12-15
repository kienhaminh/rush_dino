use super::*;
#[test]
fn paths_stay_inside_the_space_and_out_of_git_and_rushdino() {
    assert_eq!(clean_path(" docs/a.md ").unwrap(), "docs/a.md");
    assert_eq!(clean_path("docs/").unwrap(), "docs");
    for refused in [
        "../a.md",
        "/etc/hosts",
        "docs/../../a.md",
        "./a.md",
        ".git/config",
        "sub/.GIT/config",
        ".rushdino/trash/x",
        ".RushDino/x",
        "a\\b",
        "",
    ] {
        assert!(clean_path(refused).is_err(), "{refused} was accepted");
    }
}
