use super::*;

const NOW: u64 = 1_800_000_000;
const CALLER_TOKEN: &str = "rdct_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

#[test]
fn a_launch_token_works_once() {
    let tokens = LaunchTokens::default();
    let token = tokens.issue();

    assert!(tokens.redeem(&token));
    assert!(!tokens.redeem(&token), "a used token is spent");
}

#[test]
fn unknown_altered_and_foreign_launch_tokens_are_refused() {
    let tokens = LaunchTokens::default();
    let token = tokens.issue();
    let last = if token.ends_with('0') { '1' } else { '0' };
    let altered = format!("{}{last}", &token[..token.len() - 1]);
    assert_ne!(altered, token);
    let key = SessionKey::derive(b"secret");

    for candidate in [
        "",
        "rdlt_",
        altered.as_str(),
        CALLER_TOKEN,
        &key.issue(NOW),
        &token.to_uppercase(),
    ] {
        assert!(!tokens.redeem(candidate), "{candidate:?}");
    }
    assert!(tokens.redeem(&token), "refusals spend nothing");
}

#[test]
fn a_launch_token_expires() {
    let tokens = LaunchTokens::new(Duration::from_millis(20));
    let token = tokens.issue();
    std::thread::sleep(Duration::from_millis(40));

    assert!(!tokens.redeem(&token));
}

#[test]
fn pending_launch_tokens_are_bounded_oldest_first() {
    let tokens = LaunchTokens::default();
    let first = tokens.issue();
    let rest: Vec<String> = (0..MAX_PENDING).map(|_| tokens.issue()).collect();

    assert!(!tokens.redeem(&first), "the oldest was dropped");
    assert!(rest.iter().all(|token| tokens.redeem(token)));
}

#[test]
fn a_session_cookie_verifies_only_with_its_key_until_it_expires() {
    let key = SessionKey::derive(b"secret");
    let cookie = key.issue(NOW);

    assert!(key.verify(&cookie, NOW));
    assert!(key.verify(&cookie, NOW + SESSION_TTL_SECS - 1));
    assert!(!key.verify(&cookie, NOW + SESSION_TTL_SECS), "expired");
    assert!(
        !SessionKey::derive(b"other secret").verify(&cookie, NOW),
        "a rotated API secret ends every session"
    );
}

#[test]
fn forged_and_foreign_values_are_not_session_cookies() {
    let key = SessionKey::derive(b"secret");
    let cookie = key.issue(NOW);
    let (body, signature) = cookie.rsplit_once('.').unwrap();
    let mut parts = body.split('.');
    let (prefix, expires, id) = (
        parts.next().unwrap(),
        parts.next().unwrap(),
        parts.next().unwrap(),
    );
    let later = format!(
        "{prefix}.{}.{id}.{signature}",
        expires.parse::<u64>().unwrap() + 1
    );
    let other_id = format!("{prefix}.{expires}.{}.{signature}", "0".repeat(32));
    let launch = LaunchTokens::default().issue();

    for candidate in [
        "",
        body,
        later.as_str(),
        other_id.as_str(),
        &format!("{body}.{}", "0".repeat(64)),
        &format!("{body}.zz"),
        &format!("{cookie}.extra"),
        CALLER_TOKEN,
        launch.as_str(),
    ] {
        assert!(!key.verify(candidate, NOW), "{candidate:?}");
    }
}

#[test]
fn a_session_cookie_with_any_signature_digit_changed_is_refused() {
    let key = SessionKey::derive(b"secret");
    let cookie = key.issue(NOW);
    let signature_start = cookie.rfind('.').unwrap() + 1;

    for index in signature_start..cookie.len() {
        let digit = if &cookie[index..=index] == "0" {
            "1"
        } else {
            "0"
        };
        let mut altered = cookie.clone();
        altered.replace_range(index..=index, digit);
        assert!(!key.verify(&altered, NOW), "{altered:?}");
    }
}

#[test]
fn each_session_is_distinct() {
    let key = SessionKey::derive(b"secret");
    assert_ne!(key.issue(NOW), key.issue(NOW));
}

#[test]
fn legacy_cookie_sessions_cannot_be_replayed_as_explicit_credentials() {
    let secret = b"unchanged-api-secret";
    let legacy_key = mac(secret, "rushdino browser session v1");
    let current = SessionKey::derive(secret);
    for (prefix, key) in [
        ("rdbs1", legacy_key),
        ("rdbs2", legacy_key),
        ("rdbs1", current.0),
    ] {
        let body = format!("{prefix}.{}.{}", NOW + SESSION_TTL_SECS, "ab".repeat(16));
        let token = format!("{body}.{}", hex::encode(mac(&key, &body)));
        assert!(
            !current.verify(&token, NOW),
            "legacy prefix or signing domain must be refused"
        );
    }
    assert!(current.verify(&current.issue(NOW), NOW));
}
