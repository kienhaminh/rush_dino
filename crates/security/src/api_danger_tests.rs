//! How the matcher can fail:
//! - misses a dangerous route spelled another way: lowercase method, a query string, a trailing or
//!   doubled slash, a percent-encoded segment, a concrete id where the route has a parameter;
//! - misses a delete because the route is new and not listed;
//! - lets the kill switch go when the body is missing, unparseable, read from stdin or not `true`;
//! - lets a config patch through that touches `security`, or whose body it cannot see;
//! - flags reads, or writes that change nothing sensitive, so every call needs `--yes`;
//! - flags engaging the kill switch, which is the safe direction.
use super::dangerous;

#[test]
fn flags_credential_delete_and_release_writes() {
    let cases = [
        ("PATCH", "/api/credentials", None, "changes credentials"),
        (
            "patch",
            "/api/credentials?x=1",
            Some("{}"),
            "changes credentials",
        ),
        ("PATCH", "/api/credentials/", None, "changes credentials"),
        ("PATCH", "/api//credentials", None, "changes credentials"),
        ("PATCH", "/api/cred%65ntials", None, "changes credentials"),
        ("POST", "/api/profiles", Some("{}"), "changes credentials"),
        ("PUT", "/api/profiles/p1", Some("{}"), "changes credentials"),
        (
            "POST",
            "/api/providers/p1/connect-oauth/complete",
            None,
            "changes credentials",
        ),
        (
            "POST",
            "/api/providers/openrouter/connect/start",
            None,
            "changes credentials",
        ),
        ("POST", "/api/telegram/pairing", None, "changes credentials"),
        ("DELETE", "/api/projects/abc", None, "deletes data"),
        ("DELETE", "/api/some/future/route", None, "deletes data"),
        ("POST", "/api/epochs/retention", None, "deletes data"),
        ("POST", "/api/sessions/s1/reset", None, "deletes data"),
        (
            "POST",
            "/api/system/kill-switch",
            Some(r#"{"engaged":false}"#),
            "releases the kill switch",
        ),
        (
            "POST",
            "/api/system/kill-switch",
            None,
            "releases the kill switch",
        ),
        (
            "POST",
            "/api/system/kill-switch",
            Some("not json"),
            "releases the kill switch",
        ),
        (
            "POST",
            "/api/system/kill-switch",
            Some(r#"{"engaged":"true"}"#),
            "releases the kill switch",
        ),
        (
            "PATCH",
            "/api/config",
            Some(r#"{"security":{"hmac_auth_enabled":false}}"#),
            "changes security settings",
        ),
        ("PATCH", "/api/config", None, "changes security settings"),
    ];
    for (method, path, body, reason) in cases {
        assert_eq!(
            dangerous(method, path, body),
            Some(reason),
            "{method} {path} {body:?}"
        );
    }
}

#[test]
fn leaves_reads_and_ordinary_writes_alone() {
    for (method, path, body) in [
        ("GET", "/api/credentials", None),
        ("GET", "/api/config", None),
        ("GET", "/api/system/kill-switch", None),
        (
            "POST",
            "/api/system/kill-switch",
            Some(r#"{"engaged":true}"#),
        ),
        ("PATCH", "/api/config", Some(r#"{"thinking_level":"high"}"#)),
        ("POST", "/api/projects", Some(r#"{"name":"x"}"#)),
        ("POST", "/api/cron/c1/pause", None),
        ("PATCH", "/api/projects/p1", Some("{}")),
        ("POST", "/api/profilesx", Some("{}")),
    ] {
        assert_eq!(
            dangerous(method, path, body),
            None,
            "{method} {path} {body:?}"
        );
    }
}
