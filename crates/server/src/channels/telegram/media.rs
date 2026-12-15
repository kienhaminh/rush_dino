use super::{TelegramMedia, TelegramMediaKind, TelegramMediaSource};

use crate::channels::DeliveryError;

use super::{
    client::{delivery_request_error, parse_delivery_response, TelegramTarget},
    TelegramManager,
};

fn method(kind: TelegramMediaKind) -> &'static str {
    match kind {
        TelegramMediaKind::Photo => "sendPhoto",
        TelegramMediaKind::Video => "sendVideo",
        TelegramMediaKind::Animation => "sendAnimation",
        TelegramMediaKind::Audio => "sendAudio",
        TelegramMediaKind::Voice => "sendVoice",
        TelegramMediaKind::Document => "sendDocument",
        TelegramMediaKind::Sticker => "sendSticker",
        TelegramMediaKind::VideoNote => "sendVideoNote",
    }
}

impl TelegramManager {
    pub(super) async fn send_media(
        &self,
        token: &str,
        target: TelegramTarget,
        media: TelegramMedia,
        caption: &str,
    ) -> std::result::Result<i64, DeliveryError> {
        self.send_media_with_markup(token, target, media, caption, None)
            .await
    }

    pub(super) async fn send_media_with_markup(
        &self,
        token: &str,
        target: TelegramTarget,
        media: TelegramMedia,
        caption: &str,
        markup: Option<&serde_json::Value>,
    ) -> std::result::Result<i64, DeliveryError> {
        self.check_outgoing_text(caption)?;
        let method = method(media.kind);
        let field = media.kind.as_str();
        let base = self.api_base.read().await.clone();
        let request = self.client.post(format!("{base}/bot{token}/{method}"));
        let mut body = serde_json::json!({"chat_id": target.chat_id});
        if let Some(thread_id) = target.thread_id {
            body["message_thread_id"] = serde_json::json!(thread_id);
        }
        if let Some(reply_to) = target.reply_to {
            body["reply_parameters"] =
                serde_json::json!({"message_id": reply_to, "allow_sending_without_reply": true});
        }
        if media.kind.supports_caption() && !caption.is_empty() {
            body["caption"] = serde_json::json!(caption);
        }
        if let Some(markup) = markup {
            body["reply_markup"] = markup.clone();
        }
        let request = match media.source {
            TelegramMediaSource::Url(value) | TelegramMediaSource::FileId(value) => {
                self.check_outgoing_text(&value)?;
                body[field] = serde_json::json!(value);
                request.json(&body)
            }
            TelegramMediaSource::Upload { filename, bytes } => {
                self.check_outgoing_text(&filename)?;
                let bytes = self.check_outgoing_upload(bytes).await?;
                let mut form = reqwest::multipart::Form::new();
                for (key, value) in body.as_object().expect("media body is an object") {
                    let value = value
                        .as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| value.to_string());
                    form = form.text(key.clone(), value);
                }
                form = form.part(
                    field,
                    reqwest::multipart::Part::bytes(bytes).file_name(filename),
                );
                // A local video can take longer to upload than an ordinary Bot API request.
                request
                    .timeout(std::time::Duration::from_secs(120))
                    .multipart(form)
            }
        };
        let response = request.send().await.map_err(delivery_request_error)?;
        let status = response.status();
        let result: serde_json::Value =
            parse_delivery_response(response).await.map_err(|error| {
                // A gateway error can arrive after Telegram accepted the upload.
                if status != reqwest::StatusCode::TOO_MANY_REQUESTS {
                    DeliveryError::Permanent(error.message().to_owned())
                } else {
                    error
                }
            })?;
        result
            .get("message_id")
            .and_then(serde_json::Value::as_i64)
            .filter(|id| *id > 0)
            .ok_or_else(|| {
                DeliveryError::Permanent(
                    "Telegram media response had no valid message id.".to_owned(),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::{to_bytes, Body},
        http::{Request, StatusCode},
        routing::post,
        Router,
    };
    use tokio::sync::oneshot;

    async fn exchange(
        media: TelegramMedia,
        caption: &str,
        status: StatusCode,
        response: &'static str,
        markup: Option<&serde_json::Value>,
    ) -> (String, String, std::result::Result<i64, DeliveryError>) {
        let (tx, rx) = oneshot::channel();
        let tx = std::sync::Arc::new(std::sync::Mutex::new(Some(tx)));
        let app = Router::new().fallback(post(move |request: Request<Body>| {
            let tx = tx.clone();
            async move {
                let path = request.uri().path().to_owned();
                let bytes = to_bytes(request.into_body(), usize::MAX).await.unwrap();
                tx.lock()
                    .unwrap()
                    .take()
                    .unwrap()
                    .send((path, String::from_utf8(bytes.to_vec()).unwrap()))
                    .unwrap();
                (status, response)
            }
        }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let manager = TelegramManager::new(
            std::path::PathBuf::from("/unused"),
            std::sync::Arc::new(rushdino_security::SecretRedactor::new(vec![])),
        );
        *manager.api_base.write().await = format!("http://{addr}");
        let result = manager
            .send_media_with_markup(
                "test-token",
                TelegramTarget {
                    chat_id: 42,
                    thread_id: Some(7),
                    reply_to: Some(9),
                },
                media,
                caption,
                markup,
            )
            .await;
        let (path, body) = rx.await.unwrap();
        server.abort();
        (path, body, result)
    }

    #[tokio::test]
    async fn sends_json_and_multipart_media_and_requires_confirmation() {
        let media = TelegramMedia {
            kind: TelegramMediaKind::Photo,
            source: TelegramMediaSource::Url("https://example.org/a.jpg".into()),
        };
        let (path, body, result) = exchange(
            media,
            "hello",
            StatusCode::OK,
            r#"{"ok":true,"result":{"message_id":123}}"#,
            Some(&serde_json::json!({"inline_keyboard": [[{"text":"Go", "callback_data":"abc"}]]})),
        )
        .await;
        assert!(path.ends_with("/sendPhoto"));
        let body: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(body["photo"], "https://example.org/a.jpg");
        assert_eq!(body["message_thread_id"], 7);
        assert_eq!(body["reply_parameters"]["message_id"], 9);
        assert_eq!(body["caption"], "hello");
        assert_eq!(
            body["reply_markup"]["inline_keyboard"][0][0]["callback_data"],
            "abc"
        );
        assert_eq!(result.unwrap(), 123);

        let media = TelegramMedia {
            kind: TelegramMediaKind::VideoNote,
            source: TelegramMediaSource::Upload {
                filename: "note.mp4".into(),
                bytes: b"media bytes".to_vec(),
            },
        };
        let (path, body, result) = exchange(
            media,
            "ignored",
            StatusCode::OK,
            r#"{"ok":true,"result":{}}"#,
            Some(&serde_json::json!({"inline_keyboard": [[{"text":"Go", "callback_data":"abc"}]]})),
        )
        .await;
        assert!(path.ends_with("/sendVideoNote"));
        assert!(body.contains("name=\"video_note\"; filename=\"note.mp4\""));
        assert!(body.contains("media bytes"));
        assert!(body.contains("name=\"reply_parameters\""));
        assert!(body.contains("name=\"reply_markup\""));
        assert!(body.contains(r#""callback_data":"abc""#));
        assert!(!body.contains("name=\"caption\""));
        assert!(matches!(result, Err(DeliveryError::Permanent(_))));
    }

    #[tokio::test]
    async fn retries_rate_limits_but_not_ambiguous_gateway_errors() {
        for (status, response, transient) in [
            (
                StatusCode::TOO_MANY_REQUESTS,
                r#"{"ok":false,"error_code":429,"parameters":{"retry_after":3}}"#,
                true,
            ),
            (
                StatusCode::BAD_GATEWAY,
                r#"{"ok":false,"error_code":502}"#,
                false,
            ),
        ] {
            let media = TelegramMedia {
                kind: TelegramMediaKind::Document,
                source: TelegramMediaSource::FileId("id".into()),
            };
            let (_, _, result) = exchange(media, "", status, response, None).await;
            assert_eq!(
                matches!(result, Err(DeliveryError::Transient { .. })),
                transient
            );
        }
    }
}
