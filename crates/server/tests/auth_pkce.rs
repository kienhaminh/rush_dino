use rushdino_server::auth::pkce::{generate_pkce, parse_redirect_input, random_state};

#[test]
fn generates_s256_pkce_and_random_hex_state() {
    let (v1, c1) = generate_pkce();
    let (v2, c2) = generate_pkce();
    assert!(!v1.is_empty());
    assert!(!c1.is_empty());
    assert_ne!(v1, c1);
    assert_ne!(v1, v2);
    assert_ne!(c1, c2);

    let s1 = random_state();
    let s2 = random_state();
    assert_eq!(s1.len(), 32);
    assert_ne!(s1, s2);
}

#[test]
fn parses_full_url_query_string_and_bare_code() {
    let url = parse_redirect_input("http://localhost:1455/auth/callback?code=abc&state=st1");
    assert_eq!(url.code.as_deref(), Some("abc"));
    assert_eq!(url.state.as_deref(), Some("st1"));

    let query = parse_redirect_input("code=xyz&state=st2");
    assert_eq!(query.code.as_deref(), Some("xyz"));
    assert_eq!(query.state.as_deref(), Some("st2"));

    let bare = parse_redirect_input("  bare-code  ");
    assert_eq!(bare.code.as_deref(), Some("bare-code"));
    assert!(bare.state.is_none());

    let empty = parse_redirect_input("   ");
    assert!(empty.code.is_none());
    assert!(empty.state.is_none());
}
