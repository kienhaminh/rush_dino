use super::*;
use axum::{http::StatusCode, routing::post, Json, Router};
use serde_json::{json, Value};

#[tokio::test]
async fn sends_retry_only_an_explicit_negative_response_or_a_failed_connection() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let router = Router::new().route(
        "/botfixture/sendMessage",
        post(|Json(body): Json<Value>| async move {
            match body["text"].as_str().unwrap() {
                "rate limited" => (
                    StatusCode::TOO_MANY_REQUESTS,
                    json!({"ok":false,"error_code":429,"parameters":{"retry_after":7}}).to_string(),
                ),
                "rejected unavailable" => (
                    StatusCode::SERVICE_UNAVAILABLE,
                    json!({"ok":false,"error_code":503}).to_string(),
                ),
                "unknown unavailable" => {
                    (StatusCode::BAD_GATEWAY, "upstream connection closed".into())
                }
                "missing acknowledgement" => {
                    (StatusCode::OK, json!({"ok":true,"result":{}}).to_string())
                }
                "sent" => (
                    StatusCode::OK,
                    json!({"ok":true,"result":{"message_id":42}}).to_string(),
                ),
                _ => unreachable!(),
            }
        }),
    );
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let api = TelegramClient::new(&format!("http://{address}"), "fixture").unwrap();
    let rate = api
        .send_message(1, "rate limited", None, None)
        .await
        .unwrap_err();
    let SendFailure::Rejected(rate) = rate else {
        panic!("Telegram explicitly rejected the request")
    };
    assert_eq!(rate.category, "telegram_rate_limited");
    assert_eq!(rate.retry_after_secs, Some(7));
    assert!(matches!(
        api.send_message(1, "rejected unavailable", None, None)
            .await,
        Err(SendFailure::Rejected(_))
    ));
    for text in ["unknown unavailable", "missing acknowledgement"] {
        assert!(
            matches!(
                api.send_message(1, text, None, None).await,
                Err(SendFailure::Unconfirmed)
            ),
            "{text}"
        );
    }
    api.send_message(1, "sent", None, None).await.unwrap();
    server.abort();
    let socket = tokio::net::TcpSocket::new_v4().unwrap();
    socket.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let api = TelegramClient::new(
        &format!("http://{}", socket.local_addr().unwrap()),
        "fixture",
    )
    .unwrap();
    assert!(matches!(
        api.send_message(1, "not sent", None, None).await,
        Err(SendFailure::Rejected(ApiFailure {
            category: "telegram_unreachable",
            ..
        }))
    ));
}
