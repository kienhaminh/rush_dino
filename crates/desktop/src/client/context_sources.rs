//! Durable, chunked chat sources shared with the server.
use std::{path::PathBuf, time::Duration};

use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};

use super::{ApiClient, ApiError};

const PIECE: usize = 1024 * 1024;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Source {
    id: String,
    conversation_id: String,
    name: String,
    size: u64,
    written: u64,
    ready: bool,
    sha256: String,
}

impl Source {
    fn matches_upload(&self, conversation: &str, name: &str, size: u64, digest: &str) -> bool {
        self.conversation_id == conversation
            && self.name == name
            && self.size == size
            && self.sha256 == digest
            && self.written <= size
            && (!self.ready || self.written == size)
    }
}

fn error(message: impl Into<String>) -> ApiError {
    ApiError::new(message, None, None)
}
pub(crate) fn source_link_id(href: &str) -> Option<&str> {
    href.strip_prefix("rushdino://source/")
        .filter(|id| valid_id(id))
}

fn valid_id(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn transient(err: &ApiError) -> bool {
    err.retryable
        || err.status_code.is_none()
        || err
            .status_code
            .is_some_and(|s| s == 408 || s == 429 || s >= 500)
}

pub(crate) async fn retry<T, F, Fut>(mut operation: F) -> Result<T, ApiError>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<T, ApiError>>,
{
    for attempt in 0..3 {
        match operation().await {
            Err(e) if attempt < 2 && transient(&e) => {
                tokio::time::sleep(Duration::from_millis(250 * (attempt + 1))).await
            }
            result => return result,
        }
    }
    unreachable!()
}

pub fn admission_id(draft: &str, message: &str) -> String {
    let mut hash = Sha256::new();
    hash.update(draft.as_bytes());
    hash.update(message.as_bytes());
    hex::encode(hash.finalize())
}

/// Deliver saved requests for exactly this server. The immutable admission is saved
/// before the first POST so a lost response can be retried with the same identity.
pub(crate) async fn deliver_pending(
    api: std::sync::Arc<ApiClient>,
    server: String,
    remote: bool,
    store: super::source_drafts::DraftStore,
) -> Result<usize, String> {
    use super::source_drafts::{DraftTarget, PreparedDraft};
    let (records, mut errors) = store.scan().map_err(|e| e.to_string())?;
    let mut sent = 0;
    for record in records.into_iter().filter(|r| r.server == server) {
        let outcome: Result<(), String> = async {
            let conversation = match &record.target {
                DraftTarget::Chat {
                    conversation, peer, ..
                } => peer
                    .as_ref()
                    .map_or_else(|| conversation.clone(), |id| format!("desktop-peer:{id}")),
                DraftTarget::Space { conversation, .. } => conversation.clone(),
            };
            let prepared = if let Some(prepared) = record.prepared.clone() {
                prepared
            } else {
                let refs = api
                    .upload_chat_sources(&conversation, record.sources.clone(), remote)
                    .await
                    .map_err(|e| e.message)?;
                let body = crate::views::composer::attached_source_text(&record.text, &refs);
                let serialized = match &record.target {
                    DraftTarget::Space { path, parent, .. } => {
                        serde_json::to_string(&crate::models::spaces::FileMessageRequest {
                            path: path.clone(),
                            message: body.clone(),
                            parent_id: parent.clone(),
                        })
                        .map_err(|e| e.to_string())?
                    }
                    _ => body.clone(),
                };
                let prepared = PreparedDraft {
                    request_id: admission_id(&record.id, &serialized),
                    body,
                };
                store
                    .save_prepared(&record.id, prepared.clone())
                    .map_err(|e| e.to_string())?;
                prepared
            };
            match &record.target {
                DraftTarget::Chat {
                    peer: Some(peer),
                    question_id,
                    ..
                } => {
                    retry(|| {
                        api.send_direct_message(
                            peer,
                            &prepared.body,
                            &prepared.request_id,
                            question_id.as_deref(),
                        )
                    })
                    .await
                    .map_err(|e| e.message)?;
                }
                DraftTarget::Chat {
                    conversation,
                    peer: None,
                    run_id,
                    steering_request_id,
                    question_id,
                } => {
                    let steering = run_id.as_ref().zip(steering_request_id.as_ref()).map(
                        |(run_id, request_id)| crate::models::ChatSteering {
                            run_id: run_id.clone(),
                            request_id: request_id.clone(),
                        },
                    );
                    retry(|| {
                        api.submit_chat(
                            &prepared.body,
                            conversation,
                            steering.as_ref(),
                            &prepared.request_id,
                            question_id.as_deref(),
                        )
                    })
                    .await
                    .map_err(|e| e.message)?;
                }
                DraftTarget::Space {
                    space_id,
                    path,
                    parent,
                    ..
                } => {
                    let request = crate::models::spaces::FileMessageRequest {
                        path: path.clone(),
                        message: prepared.body.clone(),
                        parent_id: parent.clone(),
                    };
                    retry(|| {
                        api.space_file_message(space_id, request.clone(), &prepared.request_id)
                    })
                    .await
                    .map_err(|e| e.message)?;
                }
            }
            // A previous process may have quit between committing the outbox and
            // retiring its editable draft. Keep the outbox receipt until both are settled.
            if let Ok(identity) =
                serde_json::from_str::<crate::state::ServerIdentity>(&record.server)
            {
                store
                    .composer_store()
                    .clear_handed_off(&identity.draft_scope_for_target(&record.target), &record.id)
                    .map_err(|e| e.to_string())?;
            }
            store.remove(&record.id).map_err(|e| e.to_string())?;
            Ok(())
        }
        .await;
        match outcome {
            Ok(()) => sent += 1,
            Err(err) => errors.push(err),
        }
    }
    if errors.is_empty() {
        Ok(sent)
    } else {
        Err(errors.join("; "))
    }
}

impl ApiClient {
    pub async fn upload_chat_sources(
        &self,
        conversation: &str,
        paths: Vec<PathBuf>,
        remote: bool,
    ) -> Result<Vec<String>, ApiError> {
        let mut refs = Vec::new();
        for path in paths {
            let metadata = tokio::fs::symlink_metadata(&path)
                .await
                .map_err(|e| error(e.to_string()))?;
            if metadata.is_dir() {
                if remote {
                    refs.extend(self.upload_chat_attachments(vec![path]).await?);
                } else {
                    refs.push(path.to_string_lossy().into_owned());
                }
                continue;
            }
            if !metadata.is_file() {
                continue;
            }
            if crate::views::composer::is_image_attachment_path(&path.to_string_lossy()) {
                let uploaded = retry(|| self.upload_chat_attachments(vec![path.clone()])).await?;
                refs.extend(uploaded);
                continue;
            }
            let name = path
                .file_name()
                .ok_or_else(|| error("File has no name"))?
                .to_string_lossy()
                .into_owned();
            let mut file = tokio::fs::File::open(&path)
                .await
                .map_err(|e| error(e.to_string()))?;
            let mut hash = Sha256::new();
            let mut buf = vec![0; PIECE];
            let mut size = 0u64;
            loop {
                let n = file
                    .read(&mut buf)
                    .await
                    .map_err(|e| error(e.to_string()))?;
                if n == 0 {
                    break;
                }
                size += n as u64;
                hash.update(&buf[..n]);
            }
            let digest = hex::encode(hash.finalize());
            let body = json!({"conversationId": conversation, "name": name, "size": size, "sha256": digest});
            let source: Source =
                retry(|| self.post_json("/api/context/sources", Some(&body))).await?;
            if !valid_id(&source.id) || !source.matches_upload(conversation, &name, size, &digest) {
                return Err(error("Invalid source upload response"));
            }
            let mut offset = source.written;
            file.seek(std::io::SeekFrom::Start(offset))
                .await
                .map_err(|e| error(e.to_string()))?;
            while offset < size {
                let length = (size - offset).min(PIECE as u64) as usize;
                file.read_exact(&mut buf[..length])
                    .await
                    .map_err(|_| error("File changed while being sent; select it again"))?;
                let route = format!("/api/context/sources/{}/pieces/{offset}", source.id);
                retry(|| self.put_bytes(&route, buf[..length].to_vec())).await?;
                offset += length as u64;
            }
            let route = format!("/api/context/sources/{}/finish", source.id);
            let receipt: Source = retry(|| self.post_json(&route, None)).await?;
            if !receipt.ready
                || receipt.id != source.id
                || !receipt.matches_upload(conversation, &name, size, &digest)
            {
                return Err(error("Server did not confirm the expected source revision"));
            }
            refs.push(format!("{}\nrushdino://source/{}", name, source.id));
        }
        if refs.is_empty() {
            return Err(error("There are no regular files or folders to send"));
        }
        Ok(refs)
    }

    pub async fn download_context_source(&self, id: &str) -> Result<PathBuf, ApiError> {
        self.download_source_up_to(id, u64::MAX)
            .await?
            .ok_or_else(|| error("Source is too large"))
    }

    /// A chat preview must not transfer a large file before the user chooses Play.
    pub(crate) async fn download_source_up_to(
        &self,
        id: &str,
        limit: u64,
    ) -> Result<Option<PathBuf>, ApiError> {
        if !valid_id(id) {
            return Err(error("Invalid source link"));
        }
        let route = format!("/api/context/sources/{id}");
        let source: Source = retry(|| self.get(&route)).await?;
        if source.id != id
            || !source.ready
            || source.written != source.size
            || !valid_id(&source.sha256)
        {
            return Err(error("Source is not ready"));
        }
        if source.size > limit {
            return Ok(None);
        }
        let dir = std::env::temp_dir().join(format!("RushDino-source-{}", uuid::Uuid::new_v4()));
        #[allow(unused_mut)]
        let mut builder = tokio::fs::DirBuilder::new();
        #[cfg(unix)]
        builder.mode(0o700);
        builder
            .create(&dir)
            .await
            .map_err(|e| error(e.to_string()))?;
        let name: String = source
            .name
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ') {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let target = dir.join(if name.trim_matches(['.', ' ']).is_empty() {
            "attachment"
        } else {
            &name
        });
        let result: Result<(), ApiError> = async {
            let mut file = tokio::fs::File::create(&target)
                .await
                .map_err(|e| error(e.to_string()))?;
            let mut hash = Sha256::new();
            let mut offset = 0u64;
            while offset < source.size {
                let part = format!("{route}/pieces/{offset}");
                let bytes = retry(|| self.get_bytes(&part, Duration::from_secs(120))).await?;
                if bytes.is_empty()
                    || bytes.len() > PIECE
                    || bytes.len() as u64 > source.size - offset
                {
                    return Err(error("Invalid source download"));
                }
                file.write_all(&bytes)
                    .await
                    .map_err(|e| error(e.to_string()))?;
                hash.update(&bytes);
                offset += bytes.len() as u64;
            }
            file.flush().await.map_err(|e| error(e.to_string()))?;
            if hex::encode(hash.finalize()) != source.sha256 {
                return Err(error("Source checksum did not match"));
            }
            Ok(())
        }
        .await;
        if let Err(e) = result {
            let _ = tokio::fs::remove_dir_all(&dir).await;
            return Err(e);
        }
        Ok(Some(target))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[tokio::test]
    async fn retries_transient_failures_but_not_rejections() {
        let calls = AtomicUsize::new(0);
        let value = retry(|| async {
            if calls.fetch_add(1, Ordering::SeqCst) < 2 {
                Err(ApiError::new("disconnected", None, None))
            } else {
                Ok(7)
            }
        })
        .await
        .unwrap();
        assert_eq!(value, 7);
        assert_eq!(calls.load(Ordering::SeqCst), 3);
        let calls = AtomicUsize::new(0);
        let result: Result<(), ApiError> = retry(|| async {
            calls.fetch_add(1, Ordering::SeqCst);
            Err(ApiError::new("conflict", Some(409), None))
        })
        .await;
        assert!(result.is_err());
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn persists_prepared_delivery_across_clients_after_original_is_deleted() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let original = b"original file".to_vec();
        let digest = hex::encode(Sha256::digest(&original));
        let id = "a".repeat(64);
        let server_id = id.clone();
        let server_digest = digest.clone();
        let expected = original.clone();
        let server = tokio::spawn(async move {
            let mut first_admission = Vec::new();
            for step in 0..9 {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut data = Vec::new();
                let header_end = loop {
                    let mut buf = [0; 2048];
                    let n = stream.read(&mut buf).await.unwrap();
                    assert!(n > 0);
                    data.extend_from_slice(&buf[..n]);
                    if let Some(end) = data.windows(4).position(|w| w == b"\r\n\r\n") {
                        break end + 4;
                    }
                };
                let header = String::from_utf8_lossy(&data[..header_end]).into_owned();
                let len: usize = header
                    .lines()
                    .find_map(|line| {
                        line.split_once(':')
                            .filter(|(k, _)| k.eq_ignore_ascii_case("content-length"))
                            .map(|(_, v)| v.trim().parse().unwrap())
                    })
                    .unwrap_or(0);
                while data.len() < header_end + len {
                    let mut buf = [0; 2048];
                    let n = stream.read(&mut buf).await.unwrap();
                    assert!(n > 0);
                    data.extend_from_slice(&buf[..n]);
                }
                let metadata = json!({"id":server_id,"conversationId":"desktop-peer:bot","name":"original.txt","size":expected.len(),"written":if step == 0 {0} else {expected.len()},"ready":step >= 3,"sha256":server_digest}).to_string();
                let (status, body) = match step {
                    0 => {
                        assert!(header.starts_with("POST /api/context/sources "));
                        ("200 OK", metadata.into_bytes())
                    }
                    1 | 2 => {
                        assert!(header.starts_with("PUT /api/context/sources/"));
                        assert_eq!(&data[header_end..], expected);
                        if step == 1 {
                            ("503 Service Unavailable", b"temporary".to_vec())
                        } else {
                            ("200 OK", metadata.into_bytes())
                        }
                    }
                    3 => {
                        assert!(header.contains("/finish "));
                        ("200 OK", metadata.into_bytes())
                    }
                    4 | 5 => {
                        assert!(header.starts_with("POST /api/bots/bot/messages "));
                        if step == 4 {
                            first_admission = data[header_end..].to_vec();
                            ("409 Conflict", b"retry later".to_vec())
                        } else {
                            assert_eq!(&data[header_end..], first_admission);
                            ("200 OK", b"{}".to_vec())
                        }
                    }
                    6 | 7 => {
                        assert!(header.starts_with("GET "));
                        assert!(!header.contains("/pieces/"));
                        ("200 OK", metadata.into_bytes())
                    }
                    _ => {
                        assert!(header.contains("/pieces/0 "));
                        ("200 OK", expected.clone())
                    }
                };
                stream
                    .write_all(
                        format!(
                            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        )
                        .as_bytes(),
                    )
                    .await
                    .unwrap();
                stream.write_all(&body).await.unwrap();
            }
        });
        let dir =
            std::env::temp_dir().join(format!("rushdino-source-test-{}", uuid::Uuid::new_v4()));
        tokio::fs::create_dir_all(&dir).await.unwrap();
        let path = dir.join("original.txt");
        tokio::fs::write(&path, &original).await.unwrap();
        let store = crate::client::source_drafts::DraftStore::new(dir.join("outbox"));
        store
            .create_or_load(
                "draft",
                "server",
                crate::client::source_drafts::DraftTarget::Chat {
                    conversation: "chat".into(),
                    peer: Some("bot".into()),
                    run_id: None,
                    steering_request_id: None,
                    question_id: None,
                },
                "look",
                std::slice::from_ref(&path),
            )
            .unwrap();
        tokio::fs::remove_file(&path).await.unwrap();
        let api = std::sync::Arc::new(
            ApiClient::new(format!("http://{address}"), &"00".repeat(32)).unwrap(),
        );
        assert!(
            deliver_pending(api.clone(), "server".into(), false, store.clone())
                .await
                .is_err()
        );
        let saved = store.load("draft").unwrap().unwrap();
        assert!(saved.prepared.is_some());
        drop(api);
        let reconnected = std::sync::Arc::new(
            ApiClient::new(format!("http://{address}"), &"00".repeat(32)).unwrap(),
        );
        assert_eq!(
            deliver_pending(
                reconnected.clone(),
                "another-server".into(),
                false,
                store.clone()
            )
            .await
            .unwrap(),
            0
        );
        assert_eq!(store.load("draft").unwrap(), Some(saved));
        assert_eq!(
            deliver_pending(reconnected.clone(), "server".into(), false, store.clone())
                .await
                .unwrap(),
            1
        );
        assert!(store.load("draft").unwrap().is_none());
        assert!(
            reconnected
                .download_source_up_to(&id, 1)
                .await
                .unwrap()
                .is_none()
        );
        let downloaded = reconnected.download_context_source(&id).await.unwrap();
        assert_eq!(tokio::fs::read(&downloaded).await.unwrap(), original);
        server.await.unwrap();
        let _ = tokio::fs::remove_dir_all(downloaded.parent().unwrap()).await;
        let _ = tokio::fs::remove_dir_all(dir).await;
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn skips_symlink_attachments_without_opening_target() {
        let dir = std::env::temp_dir().join(format!(
            "rushdino-source-link-test-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let link = dir.join("link");
        std::os::unix::fs::symlink(dir.join("missing"), &link).unwrap();
        let api = ApiClient::new("http://127.0.0.1:1", &"00".repeat(32)).unwrap();
        let error = api
            .upload_chat_sources("chat", vec![link], false)
            .await
            .unwrap_err();
        assert!(error.message.contains("no regular files"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn images_upload_via_chat_uploads_without_touching_context_hub() {
        use std::sync::Mutex;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let dir = std::env::temp_dir().join(format!(
            "rushdino-image-upload-route-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let shot = dir.join("shot.png");
        let notes = dir.join("notes.txt");
        let png_bytes = b"\x89PNG\r\n\x1a\npixels".to_vec();
        let text_bytes = b"important shared doc".to_vec();
        std::fs::write(&shot, &png_bytes).unwrap();
        std::fs::write(&notes, &text_bytes).unwrap();

        let uploaded_path = format!("{}/work/uploads/shot.png", dir.display());
        let expected_source_id = "b".repeat(64);
        let expected_digest = hex::encode(Sha256::digest(&text_bytes));
        let seen_routes = std::sync::Arc::new(Mutex::new(Vec::<String>::new()));
        let server_routes = seen_routes.clone();
        let server_uploaded_path = uploaded_path.clone();
        let server_source_id = expected_source_id.clone();
        let server_digest = expected_digest.clone();
        let server_text_len = text_bytes.len();

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            for _ in 0..6 {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut data = Vec::new();
                let header_end = loop {
                    let mut buf = [0u8; 2048];
                    let n = stream.read(&mut buf).await.unwrap();
                    assert!(n > 0);
                    data.extend_from_slice(&buf[..n]);
                    if let Some(end) = data.windows(4).position(|w| w == b"\r\n\r\n") {
                        break end + 4;
                    }
                };
                let header = String::from_utf8_lossy(&data[..header_end]).into_owned();
                let first_line = header.lines().next().unwrap_or("").to_owned();
                let len: usize = header
                    .lines()
                    .find_map(|line| {
                        let (k, v) = line.split_once(':')?;
                        k.eq_ignore_ascii_case("content-length")
                            .then(|| v.trim().parse().ok())
                            .flatten()
                    })
                    .unwrap_or(0);
                while data.len() < header_end + len {
                    let mut buf = [0u8; 2048];
                    let n = stream.read(&mut buf).await.unwrap();
                    assert!(n > 0);
                    data.extend_from_slice(&buf[..n]);
                }
                server_routes.lock().unwrap().push(first_line.clone());
                let body = if first_line.starts_with("POST /api/uploads ") {
                    json!({ "id": "up-1", "chunkBytes": 1024 * 1024 }).to_string()
                } else if first_line.starts_with("PUT /api/uploads/up-1/files/0/0 ") {
                    json!({ "written": data.len() - header_end }).to_string()
                } else if first_line.starts_with("POST /api/uploads/up-1/finish ") {
                    json!({ "paths": [server_uploaded_path] }).to_string()
                } else if first_line.starts_with("POST /api/context/sources ") {
                    json!({
                        "id": server_source_id,
                        "conversationId": "chat",
                        "name": "notes.txt",
                        "size": server_text_len,
                        "written": 0,
                        "ready": false,
                        "sha256": server_digest,
                    })
                    .to_string()
                } else if first_line.starts_with("PUT /api/context/sources/") {
                    json!({
                        "id": server_source_id,
                        "conversationId": "chat",
                        "name": "notes.txt",
                        "size": server_text_len,
                        "written": server_text_len,
                        "ready": false,
                        "sha256": server_digest,
                    })
                    .to_string()
                } else if first_line.contains("/finish ") {
                    json!({
                        "id": server_source_id,
                        "conversationId": "chat",
                        "name": "notes.txt",
                        "size": server_text_len,
                        "written": server_text_len,
                        "ready": true,
                        "sha256": server_digest,
                    })
                    .to_string()
                } else {
                    panic!("unexpected request: {first_line}");
                };
                let response = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(response.as_bytes()).await.unwrap();
            }
        });

        let api = ApiClient::new(format!("http://{address}"), &"00".repeat(32)).unwrap();
        let refs = api
            .upload_chat_sources("chat", vec![shot, notes], false)
            .await
            .unwrap();
        server.await.unwrap();

        assert_eq!(
            refs,
            vec![
                uploaded_path,
                format!("notes.txt\nrushdino://source/{expected_source_id}"),
            ]
        );
        let routes = seen_routes.lock().unwrap().clone();
        assert!(routes.iter().any(|r| r.starts_with("POST /api/uploads ")));
        assert!(
            routes
                .iter()
                .any(|r| r.starts_with("POST /api/context/sources "))
        );
        assert_eq!(
            routes
                .iter()
                .filter(|r| r.starts_with("POST /api/context/sources "))
                .count(),
            1
        );

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn source_ids_are_exact_lowercase_hex() {
        assert!(valid_id(&"a1".repeat(32)));
        assert!(!valid_id(&"A1".repeat(32)));
        assert!(!valid_id(&format!("{}/../x", "a".repeat(64))));
    }
}
