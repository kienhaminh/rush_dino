//! Who an agent's `rushdino` call runs as comes only from the caller token the server issued for
//! its shell command or background process (ADR 0061), through the production router with HMAC on.
//! Writes the observations to `$CARGO_TARGET_TMPDIR/caller_tokens.json`.
//!
//! Failure modes this guards (negative cases first):
//! - the old self-reported `x-rushdino-caller` header still names an agent, or, unsigned, passes
//!   as the operator;
//! - a request that drops its token and cannot sign passes as the operator;
//! - an unknown, altered or revoked token falls back to the operator instead of 401;
//! - a token combined with a signature or a task credential is accepted ambiguously;
//! - the kill switch or resetting the conversation leaves tokens working;
//! - an agent's token in Project A reads Project B;
//! - a background process takes its owner or workspace from the request instead of the token;
//! - a background process's own token keeps working after it stops, or shows in its logs.
use std::{path::Path, time::Duration};

use reqwest::{Method, StatusCode};
use rushdino_agent::{
    caller::Caller,
    caller_tokens::{CallerToken, CALLER_TOKEN_HEADER},
};
use rushdino_common::{
    config::{AuthMethod, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};

use crate::support::{self, signed::Signed};

const SECRET: &str = "caller-tokens-secret";

struct Env {
    api: Signed,
    state: rushdino_server::AppState,
    client: reqwest::Client,
    evidence: Vec<Value>,
    _server: support::signed::OwnedServer,
}

impl Env {
    async fn start(home: &Path) -> Self {
        rushdino_common::init::ensure_rushdino_dir_at(home).expect("home");
        let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("config");
        // Starting a process needs the engine; this provider is never called.
        config.profiles = vec![ProviderProfile {
            id: "offline".to_owned(),
            name: "offline".to_owned(),
            provider_kind: Provider::Ollama,
            auth_method: AuthMethod::None,
            base_url: Some("http://127.0.0.1:9".to_owned()),
        }];
        config.chat_model_choice = Some(support::chat_on("offline", "unused"));
        config.security.hmac_auth_enabled = true;
        let credentials = CredentialsConfig {
            api_secret: Some(SECRET.to_owned()),
            ..Default::default()
        };
        let (app, state) = support::build_test_app_with_state(home, config, credentials).await;
        let server = support::signed::OwnedServer::start(app).await;
        Self {
            api: Signed::new(server.base.clone(), SECRET),
            state,
            client: reqwest::Client::new(),
            evidence: Vec::new(),
            _server: server,
        }
    }

    fn token(&self, caller: Caller) -> CallerToken {
        support::caller_token(&self.state, caller)
    }

    /// An unsigned request carrying `headers`, the way a shell without the operator's secret
    /// sends it.
    async fn unsigned(
        &mut self,
        label: &str,
        method: Method,
        path: &str,
        headers: &[(&str, String)],
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut request = self
            .client
            .request(method.clone(), format!("{}{path}", self.api.base));
        for (name, value) in headers {
            request = request.header(*name, value);
        }
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.expect("request");
        let status = response.status();
        let text = response.text().await.unwrap_or_default();
        let body = serde_json::from_str(&text).unwrap_or(Value::String(text));
        self.evidence.push(json!({
            "case": label,
            "method": method.as_str(),
            "path": path,
            "headers": headers.iter().map(|(name, _)| *name).collect::<Vec<_>>(),
            "status": status.as_u16(),
        }));
        (status, body)
    }
}

fn agent(actor: &str, conversation: &str, project: Option<&str>) -> Caller {
    Caller {
        actor: actor.into(),
        conversation: Some(conversation.into()),
        project: project.map(str::to_owned),
        ..Default::default()
    }
}

fn old_header(caller: &Caller) -> (&'static str, String) {
    ("x-rushdino-caller", serde_json::to_string(caller).unwrap())
}

fn bearer(token: &CallerToken) -> (&'static str, String) {
    (CALLER_TOKEN_HEADER, token.secret().to_owned())
}

#[tokio::test]
async fn only_a_live_server_issued_token_names_an_agent_and_nothing_falls_back_to_the_operator() {
    let home = tempfile::tempdir().unwrap();
    let mut env = Env::start(home.path()).await;
    let pool = support::server::open_db(home.path()).await;
    for (id, name) in [("p-a", "Billing"), ("p-b", "Shop")] {
        sqlx::query(
            "INSERT INTO projects (id,name,created_at,updated_at) VALUES (?,?,'now','now')",
        )
        .bind(id)
        .bind(name)
        .execute(&pool)
        .await
        .unwrap();
    }
    for (id, project) in [("a-chat", "p-a"), ("b-chat", "p-b")] {
        sqlx::query(
            "INSERT INTO conversations (id,title,created_at,updated_at,kind,owner_id,source,project_id) \
             VALUES (?,?,'2026-10-01T00:00:00Z','2026-10-01T00:00:00Z','user','local','desktop',?)",
        )
        .bind(id)
        .bind(id)
        .bind(project)
        .execute(&pool)
        .await
        .unwrap();
    }
    let in_a = agent("bronto", "a-chat", Some("p-a"));
    let main = agent("main", "desktop", None);

    // The old header alone is no credential at all with HMAC on, whoever it claims to be.
    for claimed in [&in_a, &main] {
        let (status, body) = env
            .unsigned(
                "old header, unsigned",
                Method::GET,
                "/api/sessions/b-chat",
                &[old_header(claimed)],
                None,
            )
            .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
    }
    // A shell that drops its token and cannot sign is refused, not taken as the operator.
    let (status, _) = env
        .unsigned("no credential", Method::GET, "/api/sessions", &[], None)
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    // Tokens the server never issued, altered ones and the old JSON in the token header: 401.
    let live = env.token(in_a.clone());
    let mut altered = live.secret().to_owned();
    altered.replace_range(10..11, if &altered[10..11] == "a" { "b" } else { "a" });
    for forged in [
        format!("rdct_{}", "0".repeat(64)),
        altered,
        serde_json::to_string(&in_a).unwrap(),
        String::new(),
    ] {
        let (status, body) = env
            .unsigned(
                "forged token",
                Method::GET,
                "/api/sessions",
                &[(CALLER_TOKEN_HEADER, forged.clone())],
                None,
            )
            .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{forged:?}: {body}");
    }
    // A token is the whole credential: with a signature or a task credential it is ambiguous.
    let signature = env.api.authorization("GET", "/api/sessions", b"");
    for extra in [
        ("authorization", signature),
        (
            "x-rushdino-task-token",
            "task-credential-of-someone".to_owned(),
        ),
    ] {
        let (status, _) = env
            .unsigned(
                "token plus another credential",
                Method::GET,
                "/api/sessions",
                &[bearer(&live), extra],
                None,
            )
            .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }

    // A live token works unsigned and binds the agent to its Project, whatever else it claims.
    let (status, own) = env
        .unsigned(
            "live token, own Project",
            Method::GET,
            "/api/sessions/a-chat",
            &[bearer(&live)],
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{own}");
    let (status, _) = env
        .unsigned(
            "live token, other Project, old header claims operator Main",
            Method::GET,
            "/api/sessions/b-chat",
            &[bearer(&live), old_header(&main)],
            None,
        )
        .await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "Project A's token read Project B"
    );
    let (_, listed) = env
        .unsigned(
            "live token lists sessions",
            Method::GET,
            "/api/sessions",
            &[bearer(&live)],
            None,
        )
        .await;
    let ids: Vec<&str> = listed["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|item| item["id"].as_str())
        .collect();
    assert!(
        ids.contains(&"a-chat") && !ids.contains(&"b-chat"),
        "{ids:?}"
    );
    // The signed operator still sees everything; an old header on its request is ignored.
    let (status, _) = env
        .unsigned(
            "signed operator with old header",
            Method::GET,
            "/api/sessions/b-chat",
            &[
                (
                    "authorization",
                    env.api.authorization("GET", "/api/sessions/b-chat", b""),
                ),
                old_header(&in_a),
            ],
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    // Revoked when its execution ends (the handle drops).
    let revoked = env.token(in_a.clone());
    let secret = revoked.secret().to_owned();
    drop(revoked);
    let (status, _) = env
        .unsigned(
            "revoked token",
            Method::GET,
            "/api/sessions",
            &[(CALLER_TOKEN_HEADER, secret)],
            None,
        )
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // Resetting a conversation revokes its executions' tokens and no others.
    let desktop = env.token(main.clone());
    let (status, body) = env
        .api
        .call(Method::POST, "/api/sessions/desktop/reset", Some(json!({})))
        .await;
    assert!(status.is_success(), "{body}");
    let (status, _) = env
        .unsigned(
            "token of a reset conversation",
            Method::GET,
            "/api/sessions",
            &[bearer(&desktop)],
            None,
        )
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = env
        .unsigned(
            "token of another conversation after a reset",
            Method::GET,
            "/api/sessions",
            &[bearer(&live)],
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    // Engaging the kill switch revokes every token; releasing it brings none back.
    env.api
        .post("/api/system/kill-switch", json!({"engaged": true}))
        .await;
    let mut status = StatusCode::OK;
    for _ in 0..100 {
        (status, _) = env
            .unsigned(
                "token after the kill switch",
                Method::GET,
                "/api/sessions",
                &[bearer(&live)],
                None,
            )
            .await;
        if status == StatusCode::UNAUTHORIZED {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    env.api
        .post("/api/system/kill-switch", json!({"engaged": false}))
        .await;
    let (status, _) = env
        .unsigned(
            "token after the kill switch is released",
            Method::GET,
            "/api/sessions",
            &[bearer(&live)],
            None,
        )
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    support::server::write_artifact("caller_tokens.json", &json!(env.evidence));
}

/// Main's `rushdino session search` from its shell in a Telegram chat reaches as far as that chat
/// may (ADR 0050): a linked private chat recalls desktop history, an unlinked one only itself.
/// The conversation comes from the token, so the unlinked chat cannot borrow the linked one's.
#[tokio::test]
async fn main_searches_history_from_a_telegram_chat_as_far_as_that_chat_reaches() {
    let home = tempfile::tempdir().unwrap();
    let mut env = Env::start(home.path()).await;
    let pool = support::server::open_db(home.path()).await;
    for (id, source) in [
        ("desktop", "desktop"),
        ("tg-linked", "telegram"),
        ("tg-unlinked", "telegram"),
    ] {
        sqlx::query(
            "INSERT OR IGNORE INTO conversations (id,title,created_at,updated_at,kind,owner_id,source) \
             VALUES (?,?,'2026-10-01T00:00:00Z','2026-10-01T00:00:00Z','user','local',?)",
        )
        .bind(id)
        .bind(id)
        .bind(source)
        .execute(&pool)
        .await
        .unwrap();
    }
    sqlx::query(
        "INSERT INTO telegram_chat_bindings (bot_id,chat_id,user_id,conversation_id,created_at) \
         VALUES (1,42,42,'tg-linked','2026-10-01T00:00:00Z')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO messages (id,conversation_id,role,content,created_at) \
         VALUES ('m-desktop','desktop','user','DESKTOP_ONLY_MARKER from the app','2026-10-01T00:00:01Z')",
    )
    .execute(&pool)
    .await
    .unwrap();
    pool.close().await;

    let body = json!({"args": {"action": "search", "query": "DESKTOP_ONLY_MARKER", "limit": 30}});
    let found = |result: &Value| {
        result["items"].as_array().is_some_and(|items| {
            items
                .iter()
                .any(|item| item["conversationId"] == "desktop" && item["source"] == "desktop")
        })
    };
    let linked = env.token(agent("main", "tg-linked", None));
    let (status, result) = env
        .unsigned(
            "Main searches from a linked chat",
            Method::POST,
            "/api/agent-tools/history",
            &[bearer(&linked)],
            Some(body.clone()),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert!(
        found(&result),
        "a linked chat cannot recall desktop: {result}"
    );

    let unlinked = env.token(agent("main", "tg-unlinked", None));
    let (status, result) = env
        .unsigned(
            "Main searches from an unlinked chat, old header claims the linked one",
            Method::POST,
            "/api/agent-tools/history",
            &[
                bearer(&unlinked),
                old_header(&agent("main", "tg-linked", None)),
            ],
            Some(body),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert!(
        !found(&result),
        "an unlinked chat recalled desktop: {result}"
    );
    support::server::write_artifact("caller_tokens_history.json", &json!(env.evidence));
}

/// Answers every risk-check card, so a process start that asks (no fence) can go ahead.
fn allow_every_card(api: Signed) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_millis(100)).await;
            let (_, pending) = api.call(Method::GET, "/api/input-requests", None).await;
            for item in pending["items"].as_array().into_iter().flatten() {
                let id = item["requestId"].as_str().unwrap_or_default();
                let _ = api
                    .call(
                        Method::POST,
                        &format!("/api/input-requests/{id}"),
                        Some(json!({"status": "submitted", "values": {"decision": "allow"}})),
                    )
                    .await;
            }
        }
    })
}

#[tokio::test]
async fn a_background_process_takes_owner_and_workspace_from_the_token_and_its_own_token_ends_with_it(
) {
    let home = tempfile::tempdir().unwrap();
    let mut env = Env::start(home.path()).await;
    let cards = allow_every_card(env.api.clone());
    let workspace = home.path().join("bronto-work");
    std::fs::create_dir_all(&workspace).unwrap();
    let workspace = workspace.canonicalize().unwrap();
    let bronto = Caller {
        workspace: Some(workspace.display().to_string()),
        ..agent("bronto", "desktop", None)
    };
    let raptor = agent("raptor", "desktop", None);
    let shell = env.token(bronto.clone());

    // The body and an old header claim another agent and folder; neither counts.
    let (status, started) = env
        .unsigned(
            "agent starts a process",
            Method::POST,
            "/api/background-processes",
            &[bearer(&shell), old_header(&raptor)],
            Some(json!({
                "command": "printenv RUSHDINO_CALLER_TOKEN > token.tmp && mv token.tmp token.txt; \
                            echo \"token=$RUSHDINO_CALLER_TOKEN\"; exec tail -f /dev/null",
                "name": "probe",
                "actor": "raptor",
                "workspace": "/",
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{started}");
    assert_eq!(started["owner"]["actor"], "bronto", "{started}");
    assert_eq!(started["cwd"], workspace.display().to_string(), "{started}");
    let id = started["id"].as_str().unwrap().to_owned();

    // The process's own token, read from the file it wrote: live while it runs.
    let token_file = workspace.join("token.txt");
    let own = support::server::wait_until("the process wrote its token", || async {
        std::fs::read_to_string(&token_file)
            .ok()
            .map(|text| text.trim().to_owned())
            .filter(|text| !text.is_empty())
    })
    .await;
    assert_ne!(
        own,
        shell.secret(),
        "the process reused its starter's token"
    );
    let path = format!("/api/background-processes/{id}/logs");
    let (status, logs) = env
        .unsigned(
            "process token reads its logs",
            Method::GET,
            &path,
            &[(CALLER_TOKEN_HEADER, own.clone())],
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{logs}");
    assert!(!logs.to_string().contains(&own), "{logs}");
    assert!(
        logs.to_string().contains("token=[REDACTED:caller_token]"),
        "{logs}"
    );
    // Another agent's token neither sees nor stops it.
    let other = env.token(raptor.clone());
    let (status, _) = env
        .unsigned(
            "another agent's token reads the logs",
            Method::GET,
            &path,
            &[bearer(&other)],
            None,
        )
        .await;
    assert!(status.is_client_error() && status != StatusCode::UNAUTHORIZED);

    let stop = format!("/api/background-processes/{id}/stop");
    let (status, stopped) = env
        .unsigned(
            "agent stops its process",
            Method::POST,
            &stop,
            &[bearer(&shell)],
            Some(json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{stopped}");
    let (status, _) = env
        .unsigned(
            "process token after stop",
            Method::GET,
            "/api/background-processes",
            &[(CALLER_TOKEN_HEADER, own)],
            None,
        )
        .await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "a stopped process's token works"
    );
    cards.abort();
    support::server::write_artifact("caller_tokens_background.json", &json!(env.evidence));
}
