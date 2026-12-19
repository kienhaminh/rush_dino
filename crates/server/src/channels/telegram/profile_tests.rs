use super::*;
use axum::{
    body::Bytes,
    extract::{OriginalUri, State},
    routing::post,
    Router,
};
use std::sync::Arc;
use tokio::sync::mpsc;

#[tokio::test]
async fn profile_requests_use_only_the_selected_account_and_expected_payloads() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let app = Router::new()
        .route(
            "/*path",
            post(
                |State(tx): State<mpsc::UnboundedSender<(String, Bytes)>>,
                 OriginalUri(uri): OriginalUri,
                 body: Bytes| async move {
                    tx.send((uri.path().to_owned(), body)).unwrap();
                    axum::Json(json!({"ok": true, "result": true}))
                },
            ),
        )
        .with_state(tx);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let dir = tempfile::tempdir().unwrap();
    let manager = TelegramManager::new(
        dir.path().join("credentials"),
        Arc::new(rushdino_security::SecretRedactor::new(vec![])),
    );
    *manager.api_base.write().await = format!("http://{address}");
    *manager.tokens.write().unwrap() = Some(
        [
            ("one".into(), "123:secret".into()),
            ("two".into(), "456:other".into()),
        ]
        .into(),
    );

    for (change, method, expected) in [
        (
            ProfileChange::Name("Alice".into()),
            "setMyName",
            json!({"name":"Alice"}),
        ),
        (
            ProfileChange::Description("Long".into()),
            "setMyDescription",
            json!({"description":"Long"}),
        ),
        (
            ProfileChange::ShortDescription("Short".into()),
            "setMyShortDescription",
            json!({"short_description":"Short"}),
        ),
        (
            ProfileChange::RemovePhoto,
            "removeMyProfilePhoto",
            json!({}),
        ),
    ] {
        manager
            .update_telegram_profile("two", change)
            .await
            .unwrap();
        let (path, body) = rx.recv().await.unwrap();
        assert_eq!(path, format!("/bot456:other/{method}"));
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&body).unwrap(),
            expected
        );
    }
    manager
        .update_telegram_profile("one", ProfileChange::Photo(b"jpeg-data".to_vec()))
        .await
        .unwrap();
    let (path, body) = rx.recv().await.unwrap();
    assert_eq!(path, "/bot123:secret/setMyProfilePhoto");
    let body = String::from_utf8(body.to_vec()).unwrap();
    for part in [
        "name=\"photo\"",
        "\"type\":\"static\"",
        "attach://avatar",
        "name=\"avatar\"",
        "image/jpeg",
        "jpeg-data",
    ] {
        assert!(body.contains(part), "missing {part}");
    }
    assert!(manager
        .update_telegram_profile("missing", ProfileChange::RemovePhoto)
        .await
        .is_err());
    manager
        .tokens
        .write()
        .unwrap()
        .as_mut()
        .unwrap()
        .insert("two".into(), "123:other-secret".into());
    assert!(manager
        .update_telegram_profile("one", ProfileChange::RemovePhoto)
        .await
        .is_err());
    assert!(rx.try_recv().is_err());
    server.abort();
}

#[tokio::test]
async fn request_and_api_errors_do_not_expose_token_or_server_description() {
    let app = Router::new().route(
        "/*path",
        post(|| async {
            axum::Json(
                json!({"ok": false, "error_code": 400, "description": "123:secret http://unsafe"}),
            )
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let dir = tempfile::tempdir().unwrap();
    let manager = TelegramManager::new(
        dir.path().join("credentials"),
        Arc::new(rushdino_security::SecretRedactor::new(vec![])),
    );
    *manager.api_base.write().await = format!("http://{address}");
    *manager.tokens.write().unwrap() = Some([("one".into(), "123:secret".into())].into());
    let error = manager
        .update_telegram_profile("one", ProfileChange::RemovePhoto)
        .await
        .unwrap_err()
        .to_string();
    assert!(!error.contains("secret") && !error.contains("http"));
    server.abort();
    *manager.api_base.write().await = "http://127.0.0.1:1".into();
    let error = manager
        .update_telegram_profile("one", ProfileChange::RemovePhoto)
        .await
        .unwrap_err()
        .to_string();
    assert!(!error.contains("secret") && !error.contains("http"));
}
