use super::*;

#[test]
fn a_route_policy_adds_to_the_page_policy_and_never_replaces_it() {
    assert_eq!(content_security_policy(None), CONTENT_SECURITY_POLICY);
    let sandbox = HeaderValue::from_static("sandbox");
    assert_eq!(
        content_security_policy(Some(&sandbox)),
        format!("{CONTENT_SECURITY_POLICY}; sandbox").as_str()
    );
    let page = HeaderValue::from_static(CONTENT_SECURITY_POLICY);
    assert_eq!(
        content_security_policy(Some(&page)),
        CONTENT_SECURITY_POLICY
    );
}
