use std::net::IpAddr;

use super::*;

fn ip(text: &str) -> IpAddr {
    text.parse().unwrap()
}

#[test]
fn registries_and_their_subdomains_are_known() {
    let public = [ip("140.82.112.3")];
    assert_eq!(classify("github.com", &public), Verdict::Known);
    assert_eq!(classify("codeload.github.com", &public), Verdict::Known);
    assert_eq!(classify("Index.Crates.IO.", &public), Verdict::Known);
    // A name that only ends with a known one is not it.
    assert_eq!(classify("evilgithub.com", &public), Verdict::New);
}

#[test]
fn private_addresses_are_private_by_name_or_by_resolution() {
    assert_eq!(classify("169.254.169.254", &[]), Verdict::Private);
    assert_eq!(classify("[::1]", &[]), Verdict::Private);
    assert_eq!(
        classify("intranet.example", &[ip("10.1.2.3")]),
        Verdict::Private
    );
    // A known name that resolves to a private address is reported as private.
    assert_eq!(classify("github.com", &[ip("127.0.0.1")]), Verdict::Private);
    assert_eq!(
        classify("::ffff:192.168.1.5", &[ip("::ffff:192.168.1.5")]),
        Verdict::Private
    );
}

#[test]
fn catch_hosts_are_denylisted_before_anything_else() {
    assert_eq!(
        classify("abc.webhook.site", &[ip("1.2.3.4")]),
        Verdict::Denylisted
    );
    assert_eq!(
        classify("metadata.google.internal", &[ip("169.254.169.254")]),
        Verdict::Denylisted
    );
    assert_eq!(classify("x.ngrok-free.app", &[]), Verdict::Denylisted);
}

#[test]
fn anything_else_is_new() {
    assert_eq!(
        classify("example.com", &[ip("93.184.216.34")]),
        Verdict::New
    );
}

#[test]
fn the_servers_own_public_host_is_private() {
    assert!(is_own_host(
        "rushdino.example.com",
        Some("rushdino.example.com")
    ));
    assert!(!is_own_host(
        "api.rushdino.example.com",
        Some("rushdino.example.com")
    ));
    assert!(!is_own_host("rushdino.example.com", None));
    assert!(!is_own_host("", Some("")));
}
