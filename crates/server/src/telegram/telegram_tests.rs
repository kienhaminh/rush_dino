use super::*;

#[test]
fn validates_botfather_tokens_and_rejects_malformed_values() {
    assert_eq!(
        validate_token_format("  123456:ABC-DEF_xyz123  ").unwrap(),
        "123456:ABC-DEF_xyz123"
    );
    for invalid in [
        "",
        "   ",
        "nocolon",
        "short:1",
        "123:has space",
        "123:line\nbreak",
    ] {
        assert!(validate_token_format(invalid).is_err(), "{invalid:?}");
    }
}

#[test]
fn parses_pairing_commands_and_matches_case_insensitively() {
    assert_eq!(parse_pairing_code("/pair ABC234"), Some("ABC234"));
    assert_eq!(parse_pairing_code("/start@my_bot xyz987"), Some("xyz987"));
    assert_eq!(parse_pairing_code("/start"), None);
    assert_eq!(parse_pairing_code("/pair ABC234 extra"), None);
    assert_eq!(parse_pairing_code("hello"), None);

    assert!(constant_time_eq_ci("abc234", "ABC234"));
    assert!(!constant_time_eq_ci("abc235", "ABC234"));
    assert!(!constant_time_eq_ci("abc23", "ABC234"));
}

#[test]
fn chunks_long_utf8_messages_within_telegram_limit() {
    let text = "Xin chào Việt Nam ".repeat(350);
    let chunks = chunk_telegram_text(&text, 4000);
    assert!(chunks.len() >= 2);
    for chunk in &chunks {
        assert!(chunk.chars().count() <= 4000);
        assert!(!chunk.is_empty());
    }
}
