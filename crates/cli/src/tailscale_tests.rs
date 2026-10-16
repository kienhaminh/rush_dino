use super::{parse_dns_name, serve_args};

#[test]
fn dns_name_drops_the_root_dot_and_case() {
    let status = br#"{"Self":{"DNSName":"Box.Tailnet-1234.ts.net."}}"#;
    assert_eq!(parse_dns_name(status).unwrap(), "box.tailnet-1234.ts.net");
}

#[test]
fn missing_magic_dns_is_an_error() {
    let error = parse_dns_name(br#"{"Self":{"DNSName":""}}"#).unwrap_err();
    assert!(error.to_string().contains("MagicDNS"), "{error}");
    assert!(parse_dns_name(b"not json").is_err());
}

#[test]
fn serve_proxies_tailnet_https_to_the_loopback_listener() {
    assert_eq!(
        serve_args(28848),
        ["serve", "--bg", "--https=443", "http://127.0.0.1:28848"]
    );
}
