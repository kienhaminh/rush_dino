use std::ffi::OsString;

use super::*;

#[test]
fn keeps_what_tools_need_and_drops_credentials() {
    for (name, value) in [
        ("HOME", "/Users/kim"),
        ("LANG", "en_US.UTF-8"),
        ("LC_ALL", "C"),
        ("TMPDIR", "/var/folders/x/T/"),
        ("CARGO_HOME", "/Users/kim/.cargo"),
        ("npm_config_cache", "/tmp/npm"),
        ("HTTPS_PROXY", "http://127.0.0.1:3128"),
        ("https_proxy", "http://user:pass@proxy:3128"),
        ("SSL_CERT_FILE", "/etc/ssl/cert.pem"),
        ("NODE_EXTRA_CA_CERTS", "/etc/ssl/ca.pem"),
        ("GIT_SSL_CAINFO", "/etc/ssl/ca.pem"),
        ("SystemRoot", "C:\\Windows"),
        ("JAVA_HOME", "/opt/jdk"),
    ] {
        assert!(keeps(name, value), "{name} should be kept");
    }
    for (name, value) in [
        ("OPENAI_API_KEY", "sk-1"),
        ("ANTHROPIC_API_KEY", "sk-2"),
        ("AWS_ACCESS_KEY_ID", "AKIA"),
        ("AWS_SECRET_ACCESS_KEY", "x"),
        ("AWS_SESSION_TOKEN", "x"),
        ("RUSHDINO_STORAGE__SECRET_ACCESS_KEY", "x"),
        ("GH_TOKEN", "ghp_x"),
        ("GITHUB_TOKEN", "ghp_x"),
        ("CARGO_REGISTRY_TOKEN", "x"),
        ("HOMEBREW_GITHUB_API_TOKEN", "x"),
        ("NPM_CONFIG__AUTH", "x"),
        ("npm_config_//registry.npmjs.org/:_authToken", "x"),
        ("SERVICE_AUTHKEY", "example-key"),
        ("LITESTREAM_ACCESS_KEY_ID", "x"),
        ("RUSH_DINO_API_SECRET", "x"),
        ("RUSHDINO_SETUP_CODE", "rdc1-x"),
        ("GOOGLE_APPLICATION_CREDENTIALS", "/k.json"),
        ("KUBECONFIG", "/Users/kim/.kube/config"),
        ("DATABASE_URL", "postgres://u:p@db/x"),
        ("PIP_INDEX_URL", "https://user:pass@pypi.example/simple"),
        ("GIT_CONFIG_VALUE_0", "Authorization: Bearer x"),
        ("SSH_AUTH_SOCK", "/tmp/agent.sock"),
        ("XDG_RUNTIME_DIR", "/run/user/501"),
        ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/run/user/501/bus"),
        ("SOMETHING_ELSE", "1"),
    ] {
        assert!(!keeps(name, value), "{name} should be dropped");
    }
}

#[test]
fn a_password_in_a_url_marks_a_credential_but_a_plain_url_does_not() {
    assert!(has_url_password("https://user:pass@host/x"));
    assert!(has_url_password("a https://u:p@h b"));
    assert!(!has_url_password("https://host/x@y"));
    assert!(!has_url_password("https://user@host/"));
    assert!(!has_url_password("/opt/homebrew"));
    assert!(keeps("PIP_INDEX_URL", "https://pypi.example/simple"));
}

#[test]
fn inherited_filters_a_given_environment() {
    let kept = inherited_from([
        (OsString::from("HOME"), OsString::from("/h")),
        (OsString::from("GH_TOKEN"), OsString::from("x")),
        (OsString::from("PATH"), OsString::from("/bin")),
    ]);
    assert_eq!(kept, vec![(OsString::from("HOME"), OsString::from("/h"))]);
}
