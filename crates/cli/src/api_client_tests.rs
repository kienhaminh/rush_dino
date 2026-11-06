use super::{config_file_unreadable, issued_endpoint, permission_denied};
use rushdino_common::AppError;

#[test]
fn an_issued_endpoint_needs_both_host_and_port() {
    assert_eq!(
        issued_endpoint(Some("127.0.0.1"), Some("28847")).unwrap(),
        ("127.0.0.1".to_owned(), 28847)
    );
    assert!(issued_endpoint(Some("127.0.0.1"), None).is_err());
    assert!(issued_endpoint(None, Some("28847")).is_err());
    assert!(issued_endpoint(Some(" "), Some(" ")).is_err());
    let bad = issued_endpoint(Some("127.0.0.1"), Some("nope")).unwrap_err();
    assert!(bad.to_string().contains("RUSHDINO_PORT"), "{bad}");
}

#[test]
fn only_a_permission_denied_config_counts_as_closed() {
    assert!(permission_denied(
        "Permission denied (os error 13) in /tmp/home/config.toml"
    ));
    assert!(!permission_denied("invalid type: string, expected u16"));
    assert!(!config_file_unreadable(&AppError::Validation(
        "Permission denied".into()
    )));
}
