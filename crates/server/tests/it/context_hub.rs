//! Context Hub upload recovery across a lost response and server restart.
use reqwest::{Method, StatusCode};
use rushdino_common::{AppConfig, CredentialsConfig};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::support::{self, signed::Signed, tool_llm::ToolHarness};

const ROOT: &str = "/api/context-hub/sources";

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
    let results = h
        .steps(
            "desktop",
            vec![
                vec![("tool_search", json!({"query":"context_source"}))],
                vec![("context_source", json!({"source_id":id}))],
            ],
        )
        .await;
    let result = results[1]["content"].as_str().unwrap();
    let request = h.requests.lock().unwrap().last().unwrap().clone();
    assert!(result.contains("37 blue widgets"), "{result}");
    assert!(
        result.contains(&id),
        "source link must identify the source: {result}"
    );
    assert!(request["tools"]
        .as_array()
        .unwrap()
        .iter()
        .any(|t| t["function"]["name"] == "context_source"));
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
        .tool(second_id, "context_source", json!({"source_id": id}))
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
        .tool("desktop", "context_source", json!({"source_id": id}))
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
            Some(json!({"tool": "context_source", "args": {"source_id": scripted_id}}))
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
    let space = h
        .api
        .post("/api/spaces", json!({"name":"Source scope"}))
        .await;
    let route = format!("/api/spaces/{}", space["id"].as_str().unwrap());
    let mut conversations = Vec::new();
    for name in ["first.txt", "second.txt"] {
        h.api
            .post(
                &format!("{route}/files"),
                json!({"kind":"file", "name":name}),
            )
            .await;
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
        .then(|| json!({"tool":"context_source", "args":{"source_id":source_id}}))
    }));
    for (index, path) in ["first.txt", "second.txt"].iter().enumerate() {
        let before = h.requests.lock().unwrap().len();
        let sent = h.api.post(&format!("{route}/files/messages"), json!({
            "path":path, "message":format!("Read the reference.\n\nAttached:\nevidence.txt\nrushdino://source/{id}")
        })).await;
        let run = sent["run"]["id"].as_str().expect("file chat run");
        let terminal = h.api.wait_terminal(run).await;
        assert_eq!(terminal["state"], "completed", "{terminal}");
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
            "/api/agents",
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
        .then(|| json!({"tool":"context_source", "args":{"source_id":source_id}}))
    }));
    let assigned = h.api.post(&format!("/api/agents/{bot}/assign"), json!({
        "message":format!("Read this reference.\n\nAttached:\nevidence.txt\nrushdino://source/{id}")
    })).await;
    assert_eq!(assigned["conversationId"], bot);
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
async fn crash_after_result_commit_recovers_one_visible_delivery_without_waking_the_bot() {
    use rushdino_common::config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile};
    let home = tempfile::tempdir().unwrap();
    let folder = tempfile::tempdir().unwrap();
    let (llm, mut provider) = support::tool_llm::serve_llm().await;
    let bytes = b"archived recording v1";
    let digest = hex::encode(Sha256::digest(bytes));
    let final_request = llm.pause_request_containing(&digest);
    std::fs::write(folder.path().join("take.wav"), bytes).unwrap();
    std::fs::write(folder.path().join("brief.md"), "# Take").unwrap();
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
    let secret = "delivery-recovery-fixture";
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
    let space = server
        .api
        .post("/api/spaces", json!({"path":folder.path()}))
        .await;
    let url = format!(
        "/api/spaces/{}/files/messages",
        space["id"].as_str().unwrap()
    );
    let task = json!({"tool":"space","args":{"action":"save_result","path":"take.wav","title":"Take one","operation_id":"take-one"}});
    let request =
        json!({"path":"brief.md","message":task.to_string(),"requestId":"delivery-test-1"});
    let sent = server.api.post(&url, request.clone()).await;
    let chat = sent["file"]["conversationId"].as_str().unwrap();
    final_request.wait_for_request().await;
    let results_url = format!("/api/spaces/{}/results", space["id"].as_str().unwrap());
    let results = server.api.get(&results_url).await;
    let source = results[0]["manifest"][0]["sourceId"].as_str().unwrap();
    server.crash().await;
    final_request.release();
    std::fs::write(folder.path().join("take.wav"), b"working recording v2").unwrap();
    let mut server = support::server::start_server(home.path(), port, secret).await;
    let repeat = server.api.post(&url, request).await;
    assert_eq!(repeat["run"]["id"], sent["run"]["id"]);
    server.crash().await;
    let server = support::server::start_server(home.path(), port, secret).await;
    let history = server.api.get(&format!("/api/conversations/{chat}")).await;
    let messages = history["messages"].as_array().unwrap();
    let replies: Vec<_> = messages
        .iter()
        .filter(|v| v["role"] == "assistant")
        .collect();
    assert_eq!(replies.len(), 1);
    assert!(replies[0]["content"]
        .as_str()
        .unwrap()
        .contains(&format!("rushdino://source/{source}")));
    assert_eq!(messages.iter().filter(|v| v["role"] == "user").count(), 1);
    assert_eq!(
        server.api.get(&results_url).await.as_array().unwrap().len(),
        1
    );
    assert_eq!(read_piece(&server.api, source, 0).await.1, bytes);
    let queries = llm.requests.lock().unwrap().len();
    assert_eq!(
        queries, 2,
        "first call published the result and the final call was interrupted"
    );
    server.kill().await;
    provider.stop().await;
}
