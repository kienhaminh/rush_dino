use super::clone_name;

#[test]
fn clone_name_takes_remote_addresses_only() {
    for (url, name) in [
        ("https://github.com/acme/app.git", "app"),
        ("https://github.com/acme/app", "app"),
        ("https://gitlab.com/group/sub/tool/", "tool"),
        ("ssh://git@github.com/acme/app.git", "app"),
        ("git@github.com:acme/app.git", "app"),
        ("deploy@git.example.com:repos/site", "site"),
    ] {
        assert_eq!(clone_name(url).as_deref(), Some(name), "{url}");
    }
    for url in [
        "",
        "/home/me/repo",
        "./repo",
        "file:///home/me/repo",
        "ext::sh -c touch% /tmp/x",
        "--upload-pack=touch /tmp/x",
        "-oProxyCommand=x",
        "http://example.com/repo.git",
        "https://example.com",
        "https://example.com/",
        "git@github.com::acme/app",
        "host:path",
        "a b@host:path",
        "https://example.com/.git",
        "https://example.com/..",
        "https://example.com/a\nb",
    ] {
        assert_eq!(clone_name(url), None, "{url:?}");
    }
}
