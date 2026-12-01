use serde_json::json;

use super::security::{
    PermissionPolicy, policy_from_config, policy_patch, sandbox_description, sandbox_from_config,
    sandbox_patch,
};

#[test]
fn policy_reads_each_server_value() {
    for (raw, policy) in [
        ("standard", PermissionPolicy::Standard),
        ("auto_review", PermissionPolicy::AutoReview),
        ("full_access", PermissionPolicy::FullAccess),
    ] {
        let config = json!({ "security": { "permission_policy": raw } });
        assert_eq!(policy_from_config(&config), Some(policy));
        assert_eq!(policy.as_str(), raw);
    }
}

#[test]
fn unknown_or_missing_policy_is_unavailable_not_a_default() {
    assert_eq!(policy_from_config(&json!({})), None);
    assert_eq!(
        policy_from_config(&json!({ "security": { "permission_policy": "yolo" } })),
        None
    );
}

#[test]
fn sandbox_is_on_unless_the_server_says_false() {
    assert_eq!(sandbox_from_config(&json!({ "security": {} })), Some(true));
    assert_eq!(
        sandbox_from_config(&json!({ "security": { "sandbox": true } })),
        Some(true)
    );
    assert_eq!(
        sandbox_from_config(&json!({ "security": { "sandbox": false } })),
        Some(false)
    );
    // No security block at all: the server did not say, so it is unavailable.
    assert_eq!(sandbox_from_config(&json!({})), None);
}

#[test]
fn patches_touch_only_the_changed_security_field() {
    assert_eq!(
        policy_patch(PermissionPolicy::AutoReview),
        json!({ "security": { "permission_policy": "auto_review" } })
    );
    assert_eq!(sandbox_patch(false), json!({ "security": { "sandbox": false } }));
}

#[test]
fn labels_and_descriptions_match_the_web() {
    assert_eq!(PermissionPolicy::Standard.label(), "Standard");
    assert_eq!(PermissionPolicy::AutoReview.label(), "Auto Review");
    assert_eq!(PermissionPolicy::FullAccess.label(), "Full Access");
    assert!(PermissionPolicy::AutoReview.description().contains("requires TypeSafe"));
    assert!(PermissionPolicy::FullAccess.is_broad_grant());
    assert!(!PermissionPolicy::Standard.is_broad_grant());
    assert!(sandbox_description(true).contains("only in their workspace"));
    assert!(sandbox_description(false).contains("without the write fence"));
}

#[test]
fn broad_grants_need_confirmation_and_narrowing_does_not() {
    use super::security::{SecurityChange, confirmation_for};
    let full = confirmation_for(SecurityChange::Policy(PermissionPolicy::FullAccess), PermissionPolicy::Standard, true)
        .expect("Full Access asks first");
    assert_eq!(full.confirm_label, "Turn on Full Access");
    assert!(full.body.contains("without the sandbox"));
    let off = confirmation_for(SecurityChange::Sandbox(false), PermissionPolicy::Standard, true)
        .expect("turning Sandbox off asks first");
    assert_eq!(off.confirm_label, "Turn off Sandbox");
    assert!(off.body.contains("still check dangerous commands"));
    let off_under_full = confirmation_for(SecurityChange::Sandbox(false), PermissionPolicy::FullAccess, true)
        .expect("still asks under Full Access");
    assert!(off_under_full.body.contains("Full Access already runs commands without the fence"));
    assert!(confirmation_for(SecurityChange::Sandbox(true), PermissionPolicy::Standard, false).is_none());
    assert!(confirmation_for(SecurityChange::Policy(PermissionPolicy::Standard), PermissionPolicy::FullAccess, true).is_none());
    assert!(confirmation_for(SecurityChange::Policy(PermissionPolicy::AutoReview), PermissionPolicy::Standard, true).is_none());
}

#[test]
fn auto_review_is_refused_before_sending_without_a_typesafe_key() {
    use super::security::auto_review_blocked;
    let without = json!({ "agent": { "typesafe_key_set": false }, "security": { "permission_policy": "standard" } });
    assert!(auto_review_blocked(&without).is_some());
    let with = json!({ "agent": { "typesafe_key_set": true }, "security": { "permission_policy": "standard" } });
    assert!(auto_review_blocked(&with).is_none());
    // Unknown key state: let the server decide rather than guess.
    let unknown = json!({ "security": { "permission_policy": "standard" } });
    assert!(auto_review_blocked(&unknown).is_none());
}

#[test]
fn segment_keys_move_one_step_and_stop_at_the_ends() {
    use crate::theme::segment_key_target;
    assert_eq!(segment_key_target(3, Some(0), "right"), Some(1));
    assert_eq!(segment_key_target(3, Some(2), "right"), None);
    assert_eq!(segment_key_target(3, Some(0), "left"), None);
    assert_eq!(segment_key_target(3, Some(2), "home"), Some(0));
    assert_eq!(segment_key_target(3, Some(0), "end"), Some(2));
    assert_eq!(segment_key_target(3, Some(1), "a"), None);
    assert_eq!(segment_key_target(0, None, "right"), None);
}
