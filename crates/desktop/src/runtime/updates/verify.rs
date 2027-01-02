//! Verify the running server before proceeding with a desktop update.

use crate::client::ApiClient;

/// A manifest predicts compatibility. Only the authenticated live server proves it.
pub(crate) async fn desktop(
    api: &ApiClient,
    target: super::Compatibility,
    bundled: bool,
) -> Result<(), String> {
    if bundled {
        return Ok(());
    }
    let health = api
        .health()
        .await
        .map_err(|e| format!("Could not verify the connected server. {}", e.message))?;
    if !super::Compatibility::running(&health).is_some_and(|s| s.supports(target)) {
        return Err(format!(
            "The running server does not support Desktop API {} level {}. Update the server first.",
            target.api_version, target.api_level
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::backend::{DESKTOP_API_LEVEL, DESKTOP_API_VERSION};
    use axum::{Json, Router, routing::get};
    use serde_json::json;

    #[tokio::test]
    async fn desktop_preflight_checks_live_server_health() {
        let target = crate::runtime::updates::Compatibility {
            api_version: DESKTOP_API_VERSION,
            api_level: DESKTOP_API_LEVEL,
            min_client_api_version: 1,
        };
        let app = Router::new().route(
            "/healthz",
            get(|| async {
                Json(json!({
                    "status": "ok",
                    "service": "rushdino",
                    "version": "0.10.0",
                    "api_version": DESKTOP_API_VERSION,
                    "api_level": DESKTOP_API_LEVEL,
                    "min_client_api_version": 1,
                }))
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let api = ApiClient::new(format!("http://{addr}"), "0011223344556677").unwrap();

        assert!(desktop(&api, target, false).await.is_ok());

        let higher = crate::runtime::updates::Compatibility {
            api_level: DESKTOP_API_LEVEL + 1,
            ..target
        };
        let err = desktop(&api, higher, false).await.unwrap_err();
        assert!(err.contains("does not support Desktop API"));
        assert!(desktop(&api, higher, true).await.is_ok());

        server.abort();
    }
}
