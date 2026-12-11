use super::*;
use rushdino_common::provider_failure::ProviderFailure;

#[test]
fn transient_provider_error_filters_permanent_and_non_provider_errors() {
    for kind in [
        ProviderErrorKind::RateLimited,
        ProviderErrorKind::Unavailable,
        ProviderErrorKind::ConnectFailed,
        ProviderErrorKind::StreamError,
        ProviderErrorKind::Timeout,
        ProviderErrorKind::FirstSignalTimeout,
        ProviderErrorKind::StreamStalled,
    ] {
        let err = AppError::ProviderFailed(ProviderFailure {
            kind,
            http_status: Some(503),
            message: "upstream down".into(),
        });
        assert!(is_transient_provider_error(&err), "{kind:?}");
    }

    for kind in [
        ProviderErrorKind::Rejected,
        ProviderErrorKind::AccountVerificationRequired,
        ProviderErrorKind::FreeTierRestricted,
    ] {
        let err = AppError::ProviderFailed(ProviderFailure {
            kind,
            http_status: Some(400),
            message: "bad request".into(),
        });
        assert!(!is_transient_provider_error(&err), "{kind:?}");
    }

    assert!(is_transient_provider_error(&AppError::Provider(
        "connection reset by peer".into()
    )));
    assert!(!is_transient_provider_error(&AppError::Provider(
        "401 invalid_api_key".into()
    )));
    assert!(!is_transient_provider_error(&AppError::Provider(
        "Provider is required".into()
    )));
    assert!(!is_transient_provider_error(&AppError::Validation(
        "invalid input".into()
    )));
}

#[test]
fn classify_main_failure_respects_bounds_and_non_recoverable_guards() {
    let iter_err = AppError::Agent("Agent reached its tool-call limit".into());
    assert_eq!(
        classify_main_failure(&iter_err, false, 0, true, "desktop", false),
        RecoveryDecision::WakeMain {
            kind: RecoveryKind::IterationLimit,
            summary: "reached the per-run tool-call limit".into(),
        }
    );

    let stall_err = AppError::Agent("Agent stopped after repeated tool calls".into());
    assert_eq!(
        classify_main_failure(&stall_err, false, 0, true, "session", false),
        RecoveryDecision::WakeMain {
            kind: RecoveryKind::LoopStall,
            summary: "stopped after repeating the same tool call".into(),
        }
    );

    let transient_err = AppError::ProviderFailed(ProviderFailure {
        kind: ProviderErrorKind::Timeout,
        http_status: None,
        message: "timed out".into(),
    });
    assert_eq!(
        classify_main_failure(&transient_err, false, 0, true, "desktop", false),
        RecoveryDecision::WakeMain {
            kind: RecoveryKind::TransientProvider,
            summary: "provider timeout error".into(),
        }
    );

    let runtime_err = AppError::Agent("worker panicked while parsing tool response".into());
    assert_eq!(
        classify_main_failure(&runtime_err, false, 0, true, "desktop", false),
        RecoveryDecision::WakeMain {
            kind: RecoveryKind::RuntimeStep,
            summary: "worker panicked while parsing tool response".into(),
        }
    );

    // Bounds & guards
    assert_eq!(
        classify_main_failure(&iter_err, false, 1, true, "desktop", false),
        RecoveryDecision::Skip
    );
    assert_eq!(
        classify_main_failure(&iter_err, true, 0, true, "desktop", false),
        RecoveryDecision::Skip
    );
    assert_eq!(
        classify_main_failure(&iter_err, false, 0, false, "desktop", false),
        RecoveryDecision::Skip
    );
    assert_eq!(
        classify_main_failure(&iter_err, false, 0, true, "desktop", true),
        RecoveryDecision::Skip
    );
    assert_eq!(
        classify_main_failure(&iter_err, false, 0, true, "telegram", false),
        RecoveryDecision::Skip
    );

    // Non-recoverable variants & agent approval/auth refusals
    assert_eq!(
        classify_main_failure(
            &AppError::Halted(
                rushdino_common::HaltReason::AgentPaused,
                "agent paused".into()
            ),
            false,
            0,
            true,
            "desktop",
            false,
        ),
        RecoveryDecision::Skip
    );
    assert_eq!(
        classify_main_failure(
            &AppError::Agent("Approval recovery: outcome unknown, not run again".into()),
            false,
            0,
            true,
            "desktop",
            false,
        ),
        RecoveryDecision::Skip
    );
    assert_eq!(
        classify_main_failure(
            &AppError::Agent("run aborted before output publication".into()),
            false,
            0,
            true,
            "desktop",
            false,
        ),
        RecoveryDecision::Skip
    );
}

#[test]
fn prompt_and_blocker_truncate_utf8_safely() {
    let vietnamese = "Kiểm tra lại hệ thống và báo cáo chi tiết tiếng Việt có dấu. ".repeat(40);
    let prompt = build_main_recovery_prompt(
        RecoveryKind::IterationLimit,
        "run-123",
        &vietnamese,
        "reached the per-run tool-call limit",
    );
    assert!(prompt.contains("run-123"));
    assert!(prompt.contains("Never replay risky or mutating shell commands"));
    assert!(prompt.contains("..."));

    let blocker = build_teammate_blocker_message(
        "tech-researcher",
        &vietnamese,
        "provider timeout error",
        true,
    );
    assert!(blocker.contains("tech-researcher"));
    assert!(blocker.contains("provider timeout error"));
    assert!(blocker.contains("update the operator"));

    // A bot that gave the task out recovers it itself, and its answer wakes nobody.
    let blocker = build_teammate_blocker_message(
        "tech-researcher",
        &vietnamese,
        "provider timeout error",
        false,
    );
    assert!(blocker.contains("the task you gave it"));
    assert!(blocker.contains("send the teammate a new request"));
    assert!(!blocker.contains("operator"));
}
