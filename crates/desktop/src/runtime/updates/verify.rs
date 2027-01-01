//! Verify the running server before proceeding with a desktop update.

use std::time::Duration;

use semver::Version;

use crate::client::ApiClient;
use crate::client::backend::{check_server_compat, server_behind_app};
use crate::models::{HealthResponse, UpdateStatusSnapshot};

/// A manifest predicts compatibility. Only the authenticated live server proves it.
pub(crate) async fn desktop(
    api: &ApiClient,
    target: super::Compatibility,
    bundled: bool,
) -> Result<(), String> {
    if bundled {
        return Ok(());
    }
    let (status, health) = tokio::try_join!(api.get_version_status(), api.health())
        .map_err(|e| format!("Could not verify the connected server. {}", e.message))?;
    if !health_matches(&health, &status)
        || status.apply_requested
        || status.hosted_update.is_some_and(|h| h.pending)
    {
        return Err(
            "Server is changing or unavailable. Check again before updating Desktop.".into(),
        );
    }
    if !super::Compatibility::running(&health).is_some_and(|s| s.supports(target)) {
        return Err(format!(
            "The running server does not support Desktop API {} level {}. Update the server first.",
            target.api_version, target.api_level
        ));
    }
    Ok(())
}

fn same_target(status: &UpdateStatusSnapshot, target: &str, old_id: Option<&str>) -> bool {
    if !crate::runtime::updates::decide::newer(target, &status.current_version) {
        return false;
    }
    match (old_id, &status.hosted_update) {
        (Some(id), Some(h)) => !h.pending && !id.is_empty() && id == h.deployment_id,
        (None, None) => {
            status.managed_service
                && status.install_supported
                && !status.apply_requested
                && status.failure.is_none()
                && status.interrupted_install.is_none()
                && status.staged.as_ref().is_some_and(|s| s.version == target)
        }
        _ => false,
    }
}

/// Revalidate the offer before requesting the restart, then verify the actual result.
pub(crate) async fn install(
    api: &ApiClient,
    target: &str,
    old_id: Option<&str>,
) -> Result<(UpdateStatusSnapshot, HealthResponse), String> {
    let before = api.get_version_status().await.map_err(|e| e.message)?;
    if !same_target(&before, target, old_id) {
        return Err("The server changed. Check for updates again.".to_owned());
    }
    if let Some(id) = old_id {
        let response = api.post_version_deploy(id).await.map_err(|e| e.message)?;
        if response.get("accepted").and_then(|v| v.as_bool()) != Some(true) {
            return Err("The server did not accept the update request.".into());
        }
    } else {
        let response = api.post_version_upgrade().await.map_err(|e| e.message)?;
        if response.get("status").and_then(|v| v.as_str()) != Some("queued") {
            return Err("The server did not queue the update.".into());
        }
    }
    wait_for_server(api, target, old_id).await
}

/// Hosted servers must also have left the deployment that accepted the request.
async fn wait_for_server(
    api: &ApiClient,
    target: &str,
    old_id: Option<&str>,
) -> Result<(UpdateStatusSnapshot, HealthResponse), String> {
    let target = Version::parse(target.trim_start_matches('v'))
        .map_err(|_| "Could not verify the requested server version.".to_owned())?;
    let mut reason = "The server did not respond.";
    let mut poll = tokio::time::interval(Duration::from_secs(3));
    poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    tokio::time::timeout(Duration::from_secs(120), async {
        loop {
            poll.tick().await;
            let Ok(status) = api.get_version_status().await else {
                continue;
            };
            if let Some(problem) = pending_reason(&status, &target, old_id) {
                reason = problem;
                continue;
            }
            reason = "The server did not confirm its running version.";
            let Ok(health) = api.health().await else {
                continue;
            };
            if !health_matches(&health, &status) {
                continue;
            }
            check_server_compat(&health, api.uses_device_key())?;
            if server_behind_app(&health) {
                return Err(
                    "The updated server still lacks features required by this desktop. Check for a newer server release."
                        .to_owned(),
                );
            }
            return Ok((status, health));
        }
    })
    .await
    .map_err(|_| {
        format!("Could not verify server {target} in time. {reason} Check the server before retrying.")
    })?
}

fn pending_reason(
    status: &UpdateStatusSnapshot,
    target: &Version,
    old_id: Option<&str>,
) -> Option<&'static str> {
    if let Some(old_id) = old_id {
        let Some(hosted) = status.hosted_update.as_ref() else {
            return Some("The host did not report its deployment.");
        };
        if hosted.pending
            || hosted.deployment_id.trim().is_empty()
            || hosted.deployment_id == old_id
        {
            return Some("The new deployment is not ready.");
        }
    } else {
        if status.failure.is_some() {
            return Some("The server reported an update failure.");
        }
        // The watchdog keeps installing.json through validation and activation.
        if status.interrupted_install.is_some() || status.apply_requested {
            return Some("The installation has not finished.");
        }
    }
    if !Version::parse(status.current_version.trim_start_matches('v'))
        .is_ok_and(|running| running.cmp_precedence(target).is_ge())
    {
        return Some("The server is not running the requested release yet.");
    }
    None
}

// Anonymous health omits the version. During a rollout, load balancing can
// also send the two requests to different releases.
fn health_matches(health: &HealthResponse, status: &UpdateStatusSnapshot) -> bool {
    health.status == "ok"
        && health.service.as_deref() == Some("rushdino")
        && health.version.as_deref().is_some_and(|version| {
            version.trim_start_matches('v') == status.current_version.trim_start_matches('v')
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::backend::{DESKTOP_API_LEVEL, DESKTOP_API_VERSION};
    use axum::{Json, Router, http::HeaderMap, routing::get};
    use serde_json::{Value, json};

    fn snapshot() -> Value {
        json!({
            "currentVersion": "0.10.0", "installSupported": true,
            "managedService": true, "effectiveMode": "auto"
        })
    }

    #[test]
    fn deployment_change_alone_does_not_prove_an_upgrade() {
        let target = Version::new(0, 10, 0);
        let mut value = snapshot();
        let ready = |value: &Value| {
            let status = serde_json::from_value(value.clone()).unwrap();
            pending_reason(&status, &target, Some("old")).is_none()
        };
        assert!(!ready(&value));
        value["hostedUpdate"] = json!({"deploymentId": "old", "pending": false});
        assert!(!ready(&value));
        value["hostedUpdate"] = json!({"deploymentId": "new", "pending": true});
        assert!(!ready(&value));
        value["hostedUpdate"]["pending"] = json!(false);
        for version in ["0.9.0", "0.10.0-rc.1", "unknown"] {
            value["currentVersion"] = json!(version);
            assert!(!ready(&value));
        }
        for version in ["v0.10.0", "0.11.0"] {
            value["currentVersion"] = json!(version);
            assert!(ready(&value));
        }
    }

    #[test]
    fn managed_install_must_finish_activation_without_failure() {
        let target = Version::new(0, 10, 0);
        for (key, marker) in [
            ("applyRequested", json!(true)),
            (
                "failure",
                json!({"version":"0.10.0","message":"failed","at":"now"}),
            ),
            (
                "interruptedInstall",
                json!({"version":"0.10.0","phase":"activating"}),
            ),
        ] {
            let mut value = snapshot();
            value[key] = marker;
            let status = serde_json::from_value(value).unwrap();
            assert!(pending_reason(&status, &target, None).is_some());
        }
    }

    #[test]
    fn anonymous_health_and_an_old_replica_cannot_confirm_the_release() {
        let status = serde_json::from_value(snapshot()).unwrap();
        for version in [None, Some("0.9.0")] {
            let health = serde_json::from_value(json!({
                "service": "rushdino", "status": "ok", "version": version,
                "api_version": DESKTOP_API_VERSION, "api_level": DESKTOP_API_LEVEL
            }))
            .unwrap();
            assert!(!health_matches(&health, &status));
        }
    }

    #[tokio::test]
    async fn signed_health_must_be_compatible_with_the_desktop() {
        for (api_version, min, level, compatible) in [
            (DESKTOP_API_VERSION, 1, DESKTOP_API_LEVEL, true),
            (DESKTOP_API_VERSION - 1, 1, DESKTOP_API_LEVEL, false),
            (
                DESKTOP_API_VERSION + 1,
                DESKTOP_API_VERSION + 1,
                DESKTOP_API_LEVEL,
                false,
            ),
            (DESKTOP_API_VERSION, 1, DESKTOP_API_LEVEL - 1, false),
        ] {
            let app = Router::new()
                .route("/api/version/status", get(|| async { Json(snapshot()) }))
                .route("/healthz", get(move |headers: HeaderMap| async move {
                    assert!(headers.contains_key("authorization"));
                    Json(json!({
                        "service":"rushdino", "status":"ok", "version":"0.10.0",
                        "api_version":api_version, "min_client_api_version":min, "api_level":level
                    }))
                }));
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}", listener.local_addr().unwrap());
            let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
            let api = ApiClient::new(url, &"00".repeat(32)).unwrap();
            let mut target = crate::runtime::updates::Compatibility::desktop();
            assert_eq!(desktop(&api, target, false).await.is_ok(), compatible);
            target.api_level += 1;
            assert!(desktop(&api, target, false).await.is_err());
            let result = tokio::time::timeout(
                Duration::from_secs(2),
                wait_for_server(&api, "v0.10.0", None),
            )
            .await
            .unwrap();
            server.abort();
            assert_eq!(result.is_ok(), compatible, "{result:?}");
        }
    }

    #[tokio::test]
    async fn install_revalidates_the_target_and_checks_the_running_server() {
        use axum::routing::post;
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };
        for hosted in [false, true] {
            let requests = Arc::new(AtomicUsize::new(0));
            let read = requests.clone();
            let write = requests.clone();
            let route = if hosted {
                "/api/version/deploy"
            } else {
                "/api/version/upgrade"
            };
            let app = Router::new()
                .route("/api/version/status", get(move || {
                    let done = read.load(Ordering::SeqCst) > 0;
                    async move {
                        let mut status = snapshot();
                        if !done {status["currentVersion"] = json!("0.9.0");}
                        if hosted {
                            status["managedService"] = json!(false);
                            status["installSupported"] = json!(false);
                            status["hostedUpdate"] = json!({"deploymentId":if done {"new"} else {"old"}, "pending":false});
                        } else if !done {
                            status["staged"] = json!({"version":"0.10.0", "sha256":"00"});
                        }
                        Json(status)
                    }
                }))
                .route(route, post(move |body: String| async move {
                    if hosted {
                        assert_eq!(serde_json::from_str::<Value>(&body).unwrap()["deploymentId"], "old");
                    }
                    write.fetch_add(1, Ordering::SeqCst);
                    Json(if hosted {json!({"accepted":true})} else {json!({"status":"queued"})})
                }))
                .route("/healthz", get(|| async { Json(json!({
                    "service":"rushdino", "status":"ok", "version":"0.10.0",
                    "api_version":DESKTOP_API_VERSION, "api_level":DESKTOP_API_LEVEL
                })) }));
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}", listener.local_addr().unwrap());
            let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
            let api = ApiClient::new(url, &"00".repeat(32)).unwrap();
            let id = hosted.then_some("old");
            tokio::time::timeout(Duration::from_secs(4), async {
                assert!(install(&api, "0.9.0", id).await.is_err());
                assert!(install(&api, "0.10.0", Some("stale")).await.is_err());
                assert_eq!(requests.load(Ordering::SeqCst), 0);
                let (status, health) = install(&api, "0.10.0", id).await.unwrap();
                assert_eq!(status.current_version, "0.10.0");
                assert_eq!(health.api_level, Some(DESKTOP_API_LEVEL));
                assert!(install(&api, "0.10.0", id).await.is_err());
                assert_eq!(requests.load(Ordering::SeqCst), 1);
            })
            .await
            .unwrap();
            server.abort();
        }
    }
}
