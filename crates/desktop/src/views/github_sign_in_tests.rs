use serde_json::json;

use super::*;

#[test]
fn poll_status_completes_only_on_signed_in_or_failed() {
    let account = |value| serde_json::from_value::<GithubAccount>(value).unwrap();
    assert_eq!(
        Status::after_poll(&account(json!({ "signed_in": true, "login": "octo" }))),
        Some(Status::SignedIn(Some("octo".into())))
    );
    assert_eq!(
        Status::after_poll(&account(json!({
            "signed_in": false,
            "sign_in": { "state": "failed", "reason": "GitHub did not finish the sign-in." }
        }))),
        Some(Status::Failed("GitHub did not finish the sign-in.".into()))
    );
    for still in [
        json!({ "signed_in": false }),
        json!({ "signed_in": false, "sign_in": { "state": "waiting", "code": "AB12-CD34", "url": "u" } }),
        // A sign-in that finished while the account is still being read: wait for it.
        json!({ "signed_in": false, "sign_in": { "state": "signed_in" } }),
    ] {
        assert_eq!(Status::after_poll(&account(still.clone())), None, "{still}");
    }
}
