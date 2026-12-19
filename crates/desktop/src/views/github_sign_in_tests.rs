use serde_json::json;

use super::*;

#[test]
fn the_servers_sign_in_answers_read_as_states() {
    let waiting: SignIn = serde_json::from_value(
        json!({ "state": "waiting", "code": "AB12-CD34", "url": "https://github.com/login/device" }),
    )
    .unwrap();
    assert_eq!(
        waiting,
        SignIn::Waiting {
            code: "AB12-CD34".into(),
            url: "https://github.com/login/device".into()
        }
    );
    let signed_in: SignIn = serde_json::from_value(json!({ "state": "signed_in" })).unwrap();
    assert_eq!(signed_in, SignIn::SignedIn);
}

#[test]
fn a_poll_ends_on_a_sign_in_or_on_githubs_refusal_only() {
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
