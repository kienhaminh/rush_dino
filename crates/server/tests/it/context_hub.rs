//! Context Hub upload recovery across a lost response and server restart.
use crate::support::responses_mock::{has_user_pdf, has_user_png};
use reqwest::{Method, StatusCode};
use rushdino_agent::media::documents::minimal_pdf;
use rushdino_common::{AppConfig, CredentialsConfig};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::support::{self, signed::Signed, tool_llm::ToolHarness};

const ROOT: &str = "/api/context/sources";

async fn start(api: &Signed, conversation: &str, name: &str, bytes: &[u8]) -> Value {
    let (status, result) = api
        .call(
            Method::POST,
            ROOT,
            Some(json!({
                "conversationId": conversation, "name": name, "size": bytes.len(),
                "sha256": hex::encode(Sha256::digest(bytes)),
            })),
        )
        .await;
    assert!(status.is_success(), "start: {status} {result}");
    result
}

async fn piece(api: &Signed, id: &str, offset: usize, bytes: &[u8]) -> (StatusCode, Value) {
    let path = format!("{ROOT}/{id}/pieces/{offset}");
    let response = reqwest::Client::new()
        .put(format!("{}{path}", api.base))
        .header("authorization", api.authorization("PUT", &path, bytes))
        .header("content-type", "application/octet-stream")
        .body(bytes.to_vec())
        .send()
        .await
        .expect("piece response");
    let status = response.status();
    (status, response.json().await.unwrap_or(Value::Null))
}

async fn read_piece(api: &Signed, id: &str, offset: usize) -> (StatusCode, Vec<u8>) {
    let response = api.get_raw(&format!("{ROOT}/{id}/pieces/{offset}")).await;
    let status = response.status();
    (status, response.bytes().await.unwrap().to_vec())
}

/// Forward one complete request, then discard its response before it reaches the client.
pub(super) async fn lose_response(api: &Signed, method: Method, path: &str, body: &[u8]) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy = listener.local_addr().unwrap();
    let upstream = api.base.strip_prefix("http://").unwrap().to_owned();
    let relay = tokio::spawn(async move {
        let (mut client, _) = listener.accept().await.unwrap();
        let mut server = tokio::net::TcpStream::connect(upstream).await.unwrap();
        // Requests are small and use a known Content-Length; relay the entire request.
        let mut data = Vec::new();
        let header_end = loop {
            let mut byte = [0];
            client.read_exact(&mut byte).await.unwrap();
            data.push(byte[0]);
            if data.ends_with(b"\r\n\r\n") {
                break data.len();
            }
        };
        let headers = String::from_utf8_lossy(&data[..header_end]);
        let length: usize = headers
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse().unwrap())
            })
            .unwrap_or(0);
        data.resize(header_end + length, 0);
        client.read_exact(&mut data[header_end..]).await.unwrap();
        server.write_all(&data).await.unwrap();
        // A response byte means the request reached the server and it finished its handler.
        let mut byte = [0];
        server.read_exact(&mut byte).await.unwrap();
        drop(client);
    });
    let content_type = if method == Method::POST {
        "application/json"
    } else {
        "application/octet-stream"
    };
    let response = reqwest::Client::new()
        .request(method.clone(), format!("http://{proxy}{path}"))
        .header(
            "authorization",
            api.authorization(method.as_str(), path, body),
        )
        .header("content-type", content_type)
        .body(body.to_vec())
        .send()
        .await;
    assert!(response.is_err(), "relay should discard the response");
    relay.await.unwrap();
}

#[tokio::test]
async fn lost_responses_and_crashes_preserve_exact_immutable_sources() {
    let home = tempfile::tempdir().unwrap();
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).unwrap();
    let port = support::free_port();
    let path = home.path().join("config.toml");
    let mut config = AppConfig::load_from_path(&path).unwrap();
    config.port = port;
    config.data_dir = home.path().into();
    config.db_path = home.path().join("data.db");
    config.save_to_path(&path).unwrap();
    let secret = "context-hub-integration-secret";
    CredentialsConfig {
        api_secret: Some(secret.into()),
        ..Default::default()
    }
    .save_to_path(&home.path().join("credentials.toml"))
    .unwrap();
    let mut server = support::server::start_server(home.path(), port, secret).await;
    let bytes = b"Original source: 37 blue widgets.\n";
    let created = start(&server.api, "desktop", "facts.txt", bytes).await;
    let id = created["id"].as_str().unwrap().to_owned();
    assert!(
        !id.is_empty()
            && id
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
        "{id}"
    );
    assert_eq!(created["written"], 0);
    assert_eq!(created["ready"], false);
    let split = 15;
    lose_response(
        &server.api,
        Method::PUT,
        &format!("{ROOT}/{id}/pieces/0"),
        &bytes[..split],
    )
    .await;
    let status = server.api.get(&format!("{ROOT}/{id}")).await;
    assert_eq!(status["written"], split);
    assert_eq!(status["ready"], false);
    assert!(
        !read_piece(&server.api, &id, 0).await.0.is_success(),
        "unfinished content must not be readable"
    );
    server.crash().await;
    let mut server = support::server::start_server(home.path(), port, secret).await;
    let resumed = start(&server.api, "desktop", "facts.txt", bytes).await;
    assert_eq!(resumed["id"], id);
    assert_eq!(resumed["written"], split);
    assert_eq!(
        piece(&server.api, &id, 0, &bytes[..split]).await.0,
        StatusCode::OK
    );
    assert_eq!(
        piece(&server.api, &id, split, &bytes[split..]).await.0,
        StatusCode::OK
    );
    lose_response(
        &server.api,
        Method::POST,
        &format!("{ROOT}/{id}/finish"),
        b"",
    )
    .await;
    assert_eq!(server.api.get(&format!("{ROOT}/{id}")).await["ready"], true);
    server.crash().await;
    let server = support::server::start_server(home.path(), port, secret).await;
    let (finish_status, finished) = server
        .api
        .call(Method::POST, &format!("{ROOT}/{id}/finish"), None)
        .await;
    assert!(
        finish_status.is_success(),
        "retry finish: {finish_status} {finished}"
    );
    assert_eq!(
        read_piece(&server.api, &id, 0).await,
        (StatusCode::OK, bytes[..split].to_vec())
    );
    assert_eq!(
        read_piece(&server.api, &id, split).await,
        (StatusCode::OK, bytes[split..].to_vec())
    );
    let updated = b"Updated source: 12 red widgets.\n";
    let other = start(&server.api, "desktop", "facts.txt", updated).await;
    let other_id = other["id"].as_str().unwrap();
    assert_ne!(id, other_id);
    assert_eq!(
        piece(&server.api, other_id, 0, updated).await.0,
        StatusCode::OK
    );
    let (status, body) = server
        .api
        .call(Method::POST, &format!("{ROOT}/{other_id}/finish"), None)
        .await;
    assert!(status.is_success(), "{body}");
    assert_eq!(
        read_piece(&server.api, &id, 0).await,
        (StatusCode::OK, bytes[..split].to_vec())
    );
    assert_eq!(
        read_piece(&server.api, &id, split).await,
        (StatusCode::OK, bytes[split..].to_vec())
    );
    assert_eq!(
        read_piece(&server.api, other_id, 0).await,
        (StatusCode::OK, updated.to_vec())
    );
    server.kill().await;
}

#[tokio::test]
async fn source_tool_delivers_content_only_in_its_conversation_and_survives_restart() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let bytes = b"Reference fact: 37 blue widgets.";
    let created = start(&h.api, "desktop", "facts.txt", bytes).await;
    let id = created["id"].as_str().unwrap().to_owned();
    assert_eq!(piece(&h.api, &id, 0, bytes).await.0, StatusCode::OK);
    let (status, body) = h
        .api
        .call(Method::POST, &format!("{ROOT}/{id}/finish"), None)
        .await;
    assert!(status.is_success(), "{body}");
    let (result, request) = h
        .tool_request(
            "desktop",
            "read",
            json!({"path":format!("rushdino://source/{id}")}),
        )
        .await;
    assert!(result.contains("37 blue widgets"), "{result}");
    assert!(
        result.contains(&id),
        "source link must identify the source: {result}"
    );
    assert!(request["tools"]
        .as_array()
        .unwrap()
        .iter()
        .any(|t| t["function"]["name"] == "read"));
    let detail = h.api.get("/api/conversations/desktop").await;
    let answer = detail["messages"]
        .as_array()
        .unwrap()
        .iter()
        .rev()
        .find(|message| message["role"] == "assistant" && message["tool_calls"].is_null())
        .and_then(|message| message["content"].as_str())
        .expect("visible assistant answer");
    assert!(
        answer.contains("done") && answer.contains("](") && answer.contains(&id),
        "answer missing source link: {answer}"
    );
    let answer = answer.to_owned();
    let second = h
        .api
        .post("/api/conversations", json!({"source":"session"}))
        .await;
    let second_id = second["id"].as_str().expect("second conversation id");
    let other = h
        .tool(
            second_id,
            "read",
            json!({"path": format!("rushdino://source/{id}")}),
        )
        .await;
    assert!(
        !other.contains("37 blue widgets"),
        "cross-conversation read: {other}"
    );
    h.stop().await;
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let detail = h.api.get("/api/conversations/desktop").await;
    assert!(
        detail["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|message| message["role"] == "assistant" && message["content"] == answer),
        "answer and source link missing after restart: {detail}"
    );
    let result = h
        .tool(
            "desktop",
            "read",
            json!({"path": format!("rushdino://source/{id}")}),
        )
        .await;
    assert!(result.contains("37 blue widgets"), "{result}");
    h.stop().await;
}

#[tokio::test]
async fn source_upload_rejects_invalid_bytes_and_requires_operator_signature() {
    let home = tempfile::tempdir().unwrap();
    let (server, _state, secret) = super::pairing::serve_home(home.path()).await;
    let api = Signed::new(server.base.clone(), &secret);
    let expected = b"correct bytes";
    let created = start(&api, "desktop", "proof.txt", expected).await;
    let id = created["id"].as_str().unwrap();
    let same = start(&api, "desktop", "proof.txt", expected).await;
    assert_eq!(same["id"], id);
    let other = start(&api, "another-conversation", "proof.txt", expected).await;
    assert_ne!(other["id"], id);
    assert!(!piece(&api, id, 1, b"x").await.0.is_success());
    let too_large = vec![0; 1024 * 1024 + 1];
    assert!(!piece(&api, id, 0, &too_large).await.0.is_success());
    assert_eq!(piece(&api, id, 0, b"wrong bytes!!").await.0, StatusCode::OK);
    let (status, _) = api
        .call(Method::POST, &format!("{ROOT}/{id}/finish"), None)
        .await;
    assert!(!status.is_success(), "finish accepted an incorrect hash");
    assert!(!read_piece(&api, id, 0).await.0.is_success());
    let recovered = start(&api, "desktop", "proof.txt", expected).await;
    assert_eq!(recovered["id"], id);
    assert_eq!(
        recovered["written"], 0,
        "checksum failure should allow reupload"
    );
    assert_eq!(piece(&api, id, 0, expected).await.0, StatusCode::OK);
    let (status, body) = api
        .call(Method::POST, &format!("{ROOT}/{id}/finish"), None)
        .await;
    assert!(status.is_success(), "recovered finish: {status} {body}");
    assert_eq!(
        read_piece(&api, id, 0).await,
        (StatusCode::OK, expected.to_vec())
    );
    let unsigned = reqwest::Client::new()
        .get(format!("{}{ROOT}/{id}", api.base))
        .send()
        .await
        .unwrap();
    assert_eq!(unsigned.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn attachment_turn_final_send_contains_one_persistent_source_link() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let bytes = b"Reference fact: 37 blue widgets.";
    let created = start(&h.api, "desktop", "facts.txt", bytes).await;
    let id = created["id"].as_str().unwrap().to_owned();
    assert_eq!(piece(&h.api, &id, 0, bytes).await.0, StatusCode::OK);
    let (status, body) = h
        .api
        .call(Method::POST, &format!("{ROOT}/{id}/finish"), None)
        .await;
    assert!(status.is_success(), "{body}");
    // Supersede the filename before the bot runs. A name-based lookup would now
    // give the model a different answer from the revision attached below.
    let updated = b"Reference fact: 12 red widgets.";
    let newer = start(&h.api, "desktop", "facts.txt", updated).await;
    let newer_id = newer["id"].as_str().unwrap();
    assert_ne!(id, newer_id);
    assert_eq!(piece(&h.api, newer_id, 0, updated).await.0, StatusCode::OK);
    let (status, body) = h
        .api
        .call(Method::POST, &format!("{ROOT}/{newer_id}/finish"), None)
        .await;
    assert!(status.is_success(), "{body}");
    let message = format!("What is in this file?\n\nAttached:\nfacts.txt\nrushdino://source/{id}");
    let scripted_id = id.clone();
    *h.llm.tool_responder.lock().unwrap() = Some(std::sync::Arc::new(move |request| {
        let messages = request["messages"].as_array()?;
        let last = messages.last()?;
        if last["role"] == "user"
            && last["content"]
                .as_str()?
                .contains(&format!("rushdino://source/{scripted_id}"))
        {
            Some(
                json!({"tool": "read", "args": {"path": format!("rushdino://source/{scripted_id}")}}),
            )
        } else if last["role"] == "tool" && last["content"].as_str()?.contains("37 blue widgets") {
            Some(
                json!({"tool": "send_user", "args": {"text": "There are 37 blue widgets.", "final": true}}),
            )
        } else {
            None
        }
    }));
    let answer = h.api.turn("desktop", &message).await;
    let content = answer["content"].as_str().expect("answer content");
    let link = format!("rushdino://source/{id}");
    assert!(
        content.contains("There are 37 blue widgets.")
            && content.contains("](")
            && content.contains(&link),
        "{content}"
    );
    let content = content.to_owned();
    let detail = h.api.get("/api/conversations/desktop").await;
    let visible: Vec<_> = detail["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["role"] == "assistant" && m["tool_calls"].is_null())
        .collect();
    assert_eq!(
        visible.len(),
        1,
        "final delivery must not duplicate the answer: {detail}"
    );
    assert_eq!(visible[0]["content"], content);
    h.stop().await;
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let detail = h.api.get("/api/conversations/desktop").await;
    let visible: Vec<_> = detail["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["role"] == "assistant" && m["tool_calls"].is_null())
        .collect();
    assert_eq!(visible.len(), 1, "{detail}");
    assert_eq!(visible[0]["content"], content);
    assert!(!content.contains(newer_id));
    assert_eq!(
        read_piece(&h.api, &id, 0).await,
        (StatusCode::OK, bytes.to_vec())
    );
    h.stop().await;
}

#[tokio::test]
async fn file_chat_reads_only_the_source_attached_to_its_own_conversation() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let space = crate::personal_space::local_space(
        &h.api,
        &[("first.txt", "text"), ("second.txt", "text")],
    )
    .await;
    let route = format!("/api/spaces/{space}");
    let mut conversations = Vec::new();
    for name in ["first.txt", "second.txt"] {
        let opened = h
            .api
            .post(&format!("{route}/files/open"), json!({"path":name}))
            .await;
        conversations.push(
            opened["file"]["conversationId"]
                .as_str()
                .unwrap()
                .to_owned(),
        );
    }
    assert_ne!(conversations[0], conversations[1]);
    let bytes = b"File-scoped fact: 71 silver stars.";
    let created = start(&h.api, &conversations[0], "evidence.txt", bytes).await;
    let id = created["id"].as_str().unwrap().to_owned();
    assert_eq!(piece(&h.api, &id, 0, bytes).await.0, StatusCode::OK);
    let (status, body) = h
        .api
        .call(Method::POST, &format!("{ROOT}/{id}/finish"), None)
        .await;
    assert!(status.is_success(), "{body}");
    let source_id = id.clone();
    *h.llm.tool_responder.lock().unwrap() = Some(std::sync::Arc::new(move |request| {
        let last = request["messages"].as_array()?.last()?;
        (last["role"] == "user"
            && last["content"]
                .as_str()?
                .contains(&format!("rushdino://source/{source_id}")))
        .then(|| json!({"tool":"read", "args":{"path": format!("rushdino://source/{source_id}")}}))
    }));
    for (index, path) in ["first.txt", "second.txt"].iter().enumerate() {
        let before = h.requests.lock().unwrap().len();
        let sent = h.api.post(&format!("{route}/files/messages"), json!({
            "path":path, "message":format!("Read the reference.\n\nAttached:\nevidence.txt\nrushdino://source/{id}")
        })).await;
        let chat = h
            .api
            .wait_group(sent["file"]["groupId"].as_str().expect("file chat"))
            .await;
        assert!(chat["round"].is_null(), "{chat}");
        let requests = h.requests.lock().unwrap();
        let result = requests[before..]
            .iter()
            .flat_map(|r| r["messages"].as_array().into_iter().flatten())
            .rev()
            .find(|message| message["role"] == "tool")
            .and_then(|message| message["content"].as_str())
            .expect("actual tool result");
        if index == 0 {
            assert!(
                result.contains("71 silver stars"),
                "same file denied: {result}"
            );
        } else {
            assert!(
                !result.contains("71 silver stars"),
                "other file leaked source: {result}"
            );
            assert!(
                result.contains("not found") || result.contains("error"),
                "expected denial: {result}"
            );
        }
    }
    h.stop().await;
}

#[tokio::test]
async fn direct_peer_assignment_reads_and_links_its_attached_source() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let bot_slug = "source-scout";
    let (status, created) = h
        .api
        .call(
            Method::POST,
            "/api/bots",
            Some(json!({
                "name":bot_slug, "description":"source reader", "systemPrompt":"Read the reference.",
                "inboxEnabled":true, "greet":false, "create":true
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let bot = created["id"].as_str().unwrap();
    assert_eq!(uuid::Uuid::parse_str(bot).unwrap().get_version_num(), 4);
    let bytes = b"Direct peer fact: 53 amber stones.";
    let source = start(
        &h.api,
        &format!("desktop-peer:{bot}"),
        "evidence.txt",
        bytes,
    )
    .await;
    let id = source["id"].as_str().unwrap().to_owned();
    assert_eq!(piece(&h.api, &id, 0, bytes).await.0, StatusCode::OK);
    let (status, body) = h
        .api
        .call(Method::POST, &format!("{ROOT}/{id}/finish"), None)
        .await;
    assert!(status.is_success(), "{body}");
    let source_id = id.clone();
    *h.llm.tool_responder.lock().unwrap() = Some(std::sync::Arc::new(move |request| {
        let last = request["messages"].as_array()?.last()?;
        (last["role"] == "user"
            && last["content"]
                .as_str()?
                .contains(&format!("rushdino://source/{source_id}")))
        .then(|| json!({"tool":"read", "args":{"path": format!("rushdino://source/{source_id}")}}))
    }));
    let assigned = h.api.post(&format!("/api/bots/{bot}/messages"), json!({
        "message":format!("Read this reference.\n\nAttached:\nevidence.txt\nrushdino://source/{id}")
    })).await;
    assert_eq!(assigned["conversationId"], format!("desktop-peer:{bot}"));
    let link = format!("rushdino://source/{id}");
    let answer = tokio::time::timeout(std::time::Duration::from_secs(15), async {
        loop {
            let (status, detail) = h
                .api
                .call(
                    Method::GET,
                    &format!("/api/team-activity?agent={bot}&limit=50"),
                    None,
                )
                .await;
            if status.is_success() {
                if let Some(answer) =
                    detail["items"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .find_map(|m| {
                            let content = m["content"].as_str()?;
                            (m["from_agent"] == bot
                                && content.contains("](")
                                && content.contains(&link))
                            .then(|| content.to_owned())
                        })
                {
                    break answer;
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    })
    .await;
    let answer = match answer {
        Ok(answer) => answer,
        Err(_) => {
            let detail = h
                .api
                .call(
                    Method::GET,
                    &format!("/api/team-activity?agent={bot}&limit=50"),
                    None,
                )
                .await;
            let requests = h.requests.lock().unwrap().clone();
            panic!("peer answer missing: detail={detail:?}, provider requests={requests:?}");
        }
    };
    assert!(answer.contains("done"), "{answer}");
    assert!(
        h.requests
            .lock()
            .unwrap()
            .iter()
            .flat_map(|r| r["messages"].as_array().into_iter().flatten())
            .any(|m| {
                m["role"] == "tool"
                    && m["content"]
                        .as_str()
                        .is_some_and(|s| s.contains("53 amber stones"))
            }),
        "provider did not receive peer-scoped source contents"
    );
    h.stop().await;
}

#[tokio::test]
async fn retry_after_a_crash_keeps_the_queued_check_without_waking_the_bot() {
    use rushdino_common::config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile};
    let home = tempfile::tempdir().unwrap();
    let (llm, mut provider) = support::tool_llm::serve_llm().await;
    // Only the tool result reports the queued job state.
    let final_request = llm.pause_request_containing("waiting_for_device");
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).unwrap();
    let port = support::free_port();
    let path = home.path().join("config.toml");
    let mut config = AppConfig::load_from_path(&path).unwrap();
    config.port = port;
    config.data_dir = home.path().into();
    config.db_path = home.path().join("data.db");
    config.profiles = vec![ProviderProfile {
        id: "recorded".into(),
        name: "fixture".into(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::OAuth,
        base_url: Some(format!("{}/v1", provider.base)),
    }];
    config.chat_model_choice = Some(support::chat_on("recorded", "gpt-6.2-sol"));
    config.agent.acknowledge_tool_work = false;
    config.save_to_path(&path).unwrap();
    let secret = "check-recovery-fixture";
    let mut creds = CredentialsConfig {
        api_secret: Some(secret.into()),
        ..Default::default()
    };
    creds.profiles.insert(
        "recorded".into(),
        ProfileSecrets {
            access_token: Some("recorded-test-key".into()),
            ..Default::default()
        },
    );
    creds
        .save_to_path(&home.path().join("credentials.toml"))
        .unwrap();
    let mut server = support::server::start_server(home.path(), port, secret).await;
    let space = crate::personal_space::local_space(
        &server.api,
        &[("take.wav", "audio"), ("brief.md", "doc")],
    )
    .await;
    let url = format!("/api/spaces/{space}/files/messages");
    let task = json!({"tool":"space","args":{"action":"enqueue_local_check","path":"take.wav","operation_id":"take-one"}});
    let request = json!({"path":"brief.md","message":task.to_string(),"requestId":"check-test-1"});
    let sent = server.api.post(&url, request.clone()).await;
    let chat = sent["file"]["groupId"].as_str().unwrap();
    final_request.wait_for_request().await;
    let tree = format!("/api/spaces/{space}/tree");
    let before = server.api.get(&tree).await;
    let pending = &before["entries"][0]["pendingCheck"];
    assert_eq!(pending["path"], "take.wav");
    server.crash().await;
    final_request.release();
    let server = support::server::start_server(home.path(), port, secret).await;
    let repeat = server.api.post(&url, request).await;
    assert_eq!(repeat["message"]["id"], sent["message"]["id"]);
    // Replaying the same requestId after a restart is idempotent: it does not wake the bot again,
    // records the interrupted delivery cleanly, and keeps the queued check unchanged.
    let chat = server.api.wait_group(chat).await;
    let messages = chat["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 1, "{chat}");
    assert_eq!(messages[0]["author"], "operator");
    assert_eq!(messages[0]["deliveries"][0]["state"], "failed", "{chat}");
    assert_eq!(
        &server.api.get(&tree).await["entries"][0]["pendingCheck"],
        pending
    );
    server.kill().await;
    provider.stop().await;
}

#[tokio::test]
async fn context_source_attaches_image_pixels_and_extracts_pdf_text() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;

    // Upload a tiny PNG image to Context Hub.
    let mut png_bytes = Vec::new();
    image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
        4,
        4,
        image::Rgb([20, 120, 220]),
    ))
    .write_to(
        &mut std::io::Cursor::new(&mut png_bytes),
        image::ImageFormat::Png,
    )
    .unwrap();
    let img_created = start(&h.api, "desktop", "chart.png", &png_bytes).await;
    let img_id = img_created["id"].as_str().unwrap().to_owned();
    assert_eq!(
        piece(&h.api, &img_id, 0, &png_bytes).await.0,
        StatusCode::OK
    );
    let (status, body) = h
        .api
        .call(Method::POST, &format!("{ROOT}/{img_id}/finish"), None)
        .await;
    assert!(status.is_success(), "{body}");

    // Upload a minimal PDF to Context Hub.
    let pdf_bytes = minimal_pdf("Desktop PDF Secret 42");
    let pdf_created = start(&h.api, "desktop", "brief.pdf", &pdf_bytes).await;
    let pdf_id = pdf_created["id"].as_str().unwrap().to_owned();
    assert_eq!(
        piece(&h.api, &pdf_id, 0, &pdf_bytes).await.0,
        StatusCode::OK
    );
    let (status, body) = h
        .api
        .call(Method::POST, &format!("{ROOT}/{pdf_id}/finish"), None)
        .await;
    assert!(status.is_success(), "{body}");

    // 1. Image attachment arrives directly on Role::User on turn 1 with ZERO tool calls.
    let img_prompt =
        format!("What is in this image?\n\nAttached:\nchart.png\nrushdino://source/{img_id}");
    h.api.turn("desktop", &img_prompt).await;
    let img_req = h.requests.lock().unwrap().last().unwrap().clone();
    assert!(
        has_user_png(&img_req),
        "expected direct Role::User image_url on turn 1 without tool calls: {img_req}"
    );

    // 2. Native PDF attachment arrives directly on Role::User on turn 1 with ZERO tool calls.
    let pdf_prompt = format!("Read this PDF\n\nAttached:\nbrief.pdf\nrushdino://source/{pdf_id}");
    h.api.turn("desktop", &pdf_prompt).await;
    let pdf_req = h.requests.lock().unwrap().last().unwrap().clone();
    assert!(
        has_user_pdf(&pdf_req),
        "expected direct Role::User PDF file on turn 1 without tool calls: {pdf_req}"
    );

    // 3. On-demand read still extracts PDF text when requested explicitly.
    // Keep the URI in the model call. Putting it in the user message would
    // trigger another automatic PDF attachment before the explicit read.
    let prompt = "Extract the text from the previous PDF.";
    *h.llm.tool_responder.lock().unwrap() = Some(std::sync::Arc::new(move |request| {
        let last = request["messages"].as_array()?.last()?;
        (last["role"] == "user" && last["content"].as_str()?.contains(prompt))
            .then(|| json!({"tool":"read","args":{"path":format!("rushdino://source/{pdf_id}")}}))
    }));
    let request = h.text_turn("desktop", prompt).await;
    let pdf_tool_text = request["messages"].as_array().unwrap().last().unwrap()["content"]
        .as_str()
        .expect("explicit PDF read result");
    let pdf_meta: Value =
        serde_json::from_str(crate::support::tool_llm::outside_body(pdf_tool_text))
            .unwrap_or_else(|e| panic!("expected JSON tool text, got {pdf_tool_text}: {e}"));
    assert_eq!(pdf_meta["mediaKind"], "pdf", "{pdf_meta}");
    assert!(
        pdf_meta["content"]
            .as_str()
            .is_some_and(|c| c.contains("Desktop PDF Secret 42")),
        "{pdf_meta}"
    );

    h.stop().await;
}

#[tokio::test]
async fn desktop_uploaded_image_reaches_model_without_polluting_context_hub() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;

    let uploads_dir = rushdino_common::init::work_dir(home.path()).join("uploads");
    std::fs::create_dir_all(&uploads_dir).unwrap();
    let shot_path = uploads_dir.join("shot.png");
    let mut png_bytes = Vec::new();
    image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(2, 2, image::Rgb([15, 90, 210])))
        .write_to(
            &mut std::io::Cursor::new(&mut png_bytes),
            image::ImageFormat::Png,
        )
        .unwrap();
    std::fs::write(&shot_path, &png_bytes).unwrap();

    let prompt = format!(
        "Check this screenshot\n\nAttached:\n{}",
        shot_path.display()
    );
    h.api.turn("desktop", &prompt).await;
    let req = h.requests.lock().unwrap().last().unwrap().clone();
    assert!(
        has_user_png(&req),
        "expected direct Role::User image_url from work/uploads without tool calls: {req}"
    );

    let hub_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM context_sources")
        .fetch_one(h.state.pool().as_ref())
        .await
        .unwrap();
    assert_eq!(
        hub_count, 0,
        "Desktop chat image uploads must not pollute context_sources"
    );

    h.stop().await;
}

#[tokio::test]
async fn send_user_files_and_widgets_survive_main_and_peer_delivery() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let bot = h
        .api
        .post(
            "/api/bots",
            json!({
                "name":"courier","description":"Checks deliveries","greet":false,"create":true,
                "systemPrompt":"Share saved results.","inboxEnabled":true
            }),
        )
        .await;
    let peer = bot["id"].as_str().unwrap();
    let mut png = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(2, 2)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let files = std::collections::BTreeMap::from([
        ("sample.png", png.get_ref().as_slice()),
        (
            "clip.mp4",
            include_bytes!("../fixtures/telegram-video.mp4").as_slice(),
        ),
        (
            "speech.mp3",
            include_bytes!("../fixtures/send-tone.mp3").as_slice(),
        ),
        ("notes.txt", "Gửi bốn tệp".as_bytes()),
    ]);
    let mut attachments = Vec::new();
    for (name, data) in &files {
        let path = home.path().join("documents").join(name);
        std::fs::write(&path, data).unwrap();
        attachments.push(json!({"path":path}));
    }
    *h.llm.tool_responder.lock().unwrap() = Some(std::sync::Arc::new(move |req| {
        let last = req["messages"].as_array()?.last()?;
        if last["role"] != "user" || !last["content"].as_str()?.contains("deliver-demo") {
            return None;
        }
        let names = req["tools"]
            .as_array()?
            .iter()
            .map(|v| v["function"]["name"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert!(names.contains(&"send_user"));
        assert!(!names.contains(&"render_ui"));
        let send = req["tools"]
            .as_array()?
            .iter()
            .find(|t| t["function"]["name"] == "send_user")?;
        let batching = "Batch ready messages in order.";
        assert_eq!(
            send["function"]["description"]
                .as_str()?
                .matches(batching)
                .count(),
            1
        );
        assert_eq!(req.to_string().matches(batching).count(), 1);
        let fields = &send["function"]["parameters"]["properties"];
        assert!(
            fields["ui"].is_object()
                && fields["attachments"]["items"]["properties"]["path"].is_object(),
            "{send}"
        );
        let role = if last["content"].as_str()?.contains("deliver-demo-main") {
            "main"
        } else {
            "peer"
        };
        let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("send_user");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(format!("{role}.json")), req["tools"].to_string()).unwrap();
        Some(json!({"tool":"send_user","args":{
            "attachments":attachments,
            "ui":{"title":"Delivery","summary":"Four files","blocks":[{"type":"kpi","label":"Files","value":4}]},
            "final":true
        }}))
    }));
    let answer = h.api.turn("desktop", "deliver-demo-main").await;
    assert!(
        answer["content"]
            .as_str()
            .unwrap()
            .contains("![sample.png]"),
        "{answer}"
    );
    let queued = h
        .api
        .post(
            &format!("/api/bots/{peer}/messages"),
            json!({"message":"deliver-demo-peer"}),
        )
        .await;
    assert_eq!(queued["agentId"], peer);
    let peer_chat = format!("desktop-peer:{peer}");
    crate::support::server::wait_until("peer attachment delivery", || async {
        let result = h
            .api
            .get(&format!("/api/team-activity?agent={peer}&limit=50"))
            .await;
        result["items"]
            .as_array()?
            .iter()
            .find(|m| {
                m["from_agent"] == peer
                    && m["content"]
                        .as_str()
                        .is_some_and(|s| s.contains("![sample.png]"))
            })
            .cloned()
    })
    .await;
    let pool = h.state.pool();
    let copies: Vec<(String, String, String)> =
        sqlx::query_as("SELECT conversation_id,name,id FROM context_sources WHERE ready=1")
            .fetch_all(pool.as_ref())
            .await
            .unwrap();
    for chat in ["desktop", peer_chat.as_str()] {
        for &name in files.keys() {
            assert!(
                copies.iter().any(|(c, n, _)| c == chat && n == name),
                "{copies:?}"
            );
        }
    }
    drop(pool);
    h.stop().await;
    for name in files.keys() {
        std::fs::remove_file(home.path().join("documents").join(name)).unwrap();
    }
    let h = ToolHarness::start(home.path(), |_| {}).await;
    for (_, name, id) in copies {
        assert_eq!(
            read_piece(&h.api, &id, 0).await,
            (StatusCode::OK, files[name.as_str()].to_vec())
        );
    }
    let detail = h.api.get("/api/conversations/desktop").await;
    let replies: Vec<_> = detail["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["role"] == "assistant" && m["tool_calls"].is_null())
        .collect();
    assert_eq!(replies.len(), 1, "{detail}");
    assert!(replies[0].to_string().contains("ui_widget"), "{detail}");
    assert_eq!(
        replies[0]["content"]
            .as_str()
            .unwrap()
            .matches("rushdino://source/")
            .count(),
        4
    );
    h.stop().await;
}
