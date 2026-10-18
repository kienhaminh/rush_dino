use super::*;

#[test]
fn compare_urls_come_from_github_remotes_only() {
    for remote in [
        "https://github.com/kienhaminh/rush_dino.git",
        "git@github.com:kienhaminh/rush_dino.git",
        "ssh://git@github.com/kienhaminh/rush_dino",
    ] {
        assert_eq!(
            compare_url(remote, "dev", "rushdino/shop-ab12").as_deref(),
            Some(
                "https://github.com/kienhaminh/rush_dino/compare/dev...rushdino/shop-ab12?expand=1"
            ),
            "{remote}"
        );
    }
    assert_eq!(compare_url("/tmp/origin.git", "main", "b"), None);
    assert_eq!(compare_url("https://gitlab.com/a/b.git", "main", "b"), None);
    assert_eq!(pr_base("origin/dev"), "dev");
}

#[test]
fn pull_request_urls_must_be_https() {
    assert_eq!(
        checked_pr_url(" https://github.com/a/b/pull/7 ").unwrap(),
        "https://github.com/a/b/pull/7"
    );
    for bad in [
        "http://github.com/a/b/pull/7",
        "javascript:alert(1)",
        "pull 7",
    ] {
        assert!(checked_pr_url(bad).is_err(), "{bad}");
    }
}
