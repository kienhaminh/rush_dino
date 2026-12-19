use std::{os::unix::fs::PermissionsExt as _, path::PathBuf, sync::Arc, time::Duration};

use super::*;

#[test]
fn the_code_and_page_come_from_the_clis_lines() {
    assert_eq!(
        one_time_code("! First copy your one-time code: AB12-CD34"),
        Some("AB12-CD34".to_owned())
    );
    assert_eq!(
        one_time_code("! First copy your one-time code: ab12-cd34"),
        None
    );
    assert_eq!(
        one_time_code("! First copy your one-time code: AB12CD34"),
        None
    );
    assert_eq!(one_time_code("Open this URL to continue"), None);
    assert_eq!(
        device_page(
            "Open this URL to continue in your web browser: https://github.com/login/device"
        ),
        Some(DEVICE_PAGE.to_owned())
    );
    assert_eq!(device_page("see https://example.com/login/device"), None);
}

#[test]
fn a_failure_quotes_the_clis_last_words() {
    let lines = vec![
        "! First copy your one-time code: AB12-CD34".to_owned(),
        "error: access denied".to_owned(),
    ];
    assert_eq!(
        failure_reason(&lines, "GitHub did not finish the sign-in."),
        "GitHub did not finish the sign-in. The GitHub CLI said: error: access denied"
    );
    assert_eq!(failure_reason(&[], "Stopped."), "Stopped.");
}

/// A stand-in for `gh auth login --web` that shows a code, then ends with `exit`.
fn fake_gh(dir: &tempfile::TempDir, exit: i32) -> PathBuf {
    let path = dir.path().join("gh");
    std::fs::write(
        &path,
        format!(
            "#!/bin/sh\n\
             echo '! First copy your one-time code: AB12-CD34' >&2\n\
             echo 'Open this URL to continue in your web browser: https://github.com/login/device' >&2\n\
             sleep 0.3\n\
             echo 'error: access denied' >&2\n\
             exit {exit}\n"
        ),
    )
    .unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

async fn settled(login: &DeviceLogin) -> SignIn {
    for _ in 0..100 {
        match login.state() {
            Some(SignIn::Waiting { .. }) | None => {
                tokio::time::sleep(Duration::from_millis(50)).await
            }
            Some(state) => return state,
        }
    }
    panic!("the sign-in never finished");
}

#[tokio::test]
async fn a_sign_in_shows_the_code_then_reports_the_clis_answer() {
    let dir = tempfile::tempdir().unwrap();
    let login = DeviceLogin::default();
    let called = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = Arc::clone(&called);
    let started = login
        .start(
            fake_gh(&dir, 0),
            Box::new(move || {
                Box::pin(async move { flag.store(true, std::sync::atomic::Ordering::SeqCst) })
            }),
        )
        .await
        .unwrap();
    assert_eq!(
        started,
        SignIn::Waiting {
            code: "AB12-CD34".to_owned(),
            url: DEVICE_PAGE.to_owned()
        }
    );
    // A second start while it waits shows the same code.
    let again = login
        .start(fake_gh(&dir, 0), Box::new(|| Box::pin(async {})))
        .await
        .unwrap();
    assert_eq!(again, started);
    assert_eq!(settled(&login).await, SignIn::SignedIn);
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(called.load(std::sync::atomic::Ordering::SeqCst));
}

#[tokio::test]
async fn a_refused_sign_in_says_why_and_a_missing_cli_is_named() {
    let dir = tempfile::tempdir().unwrap();
    let login = DeviceLogin::default();
    login
        .start(fake_gh(&dir, 1), Box::new(|| Box::pin(async {})))
        .await
        .unwrap();
    assert_eq!(
        settled(&login).await,
        SignIn::Failed {
            reason: "GitHub did not finish the sign-in. The GitHub CLI said: error: access denied"
                .to_owned()
        }
    );
    let missing = DeviceLogin::default()
        .start(dir.path().join("no-gh"), Box::new(|| Box::pin(async {})))
        .await
        .unwrap_err();
    assert!(matches!(
        missing,
        AppError::Refused {
            code: "github_cli_missing",
            ..
        }
    ));
}

#[tokio::test]
async fn cancelling_stops_the_waiting_sign_in() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gh");
    std::fs::write(
        &path,
        "#!/bin/sh\necho '! First copy your one-time code: AB12-CD34' >&2\nsleep 30\n",
    )
    .unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    let login = DeviceLogin::default();
    login
        .start(path, Box::new(|| Box::pin(async {})))
        .await
        .unwrap();
    login.cancel();
    assert!(matches!(settled(&login).await, SignIn::Failed { .. }));
}
