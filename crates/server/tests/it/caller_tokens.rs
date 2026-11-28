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
//! - resetting the conversation leaves tokens working;
//! - a teammate's token reads the operator's sessions or runs;
//! - a token other than Main's starts a turn in the operator's chat or a session; Main's words
//!   are stored as the user's;
//! - a background process takes its owner or workspace from the request instead of the token;
//! - a background process's own token keeps working after it stops, or shows in its logs;
//! - a background session (actor `main`, depth 0) passes as Main, starts a turn, or writes;
//! - an agent other than Main lists or opens the operator's general sessions or their runs.
use std::{path::Path, time::Duration};

use reqwest::{Method, StatusCode};
use rushdino_agent::{
    caller::{Caller, Turn},
    caller_tokens::{CallerToken, CALLER_TOKEN_HEADER},
};
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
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
    _llm: support::signed::OwnedServer,
}

impl Env {
    async fn start(home: &Path) -> Self {
        rushdino_common::init::ensure_rushdino_dir_at(home).expect("home");
        let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("config");
        // Starting a process needs the engine; only a run of scripted `steps` calls this provider.
        let (_, llm) = support::tool_llm::serve_llm().await;
        config.profiles = vec![ProviderProfile {
            id: "offline".to_owned(),
            name: "offline".to_owned(),
            provider_kind: Provider::OpenAI,
            auth_method: AuthMethod::ApiKey,
            base_url: Some(format!("{}/v1", llm.base)),
        }];
        config.chat_model_choice = Some(support::chat_on("offline", "gpt-6.1-terra"));
        let credentials = CredentialsConfig {
            api_secret: Some(SECRET.to_owned()),
            profiles: [(
                "offline".to_owned(),
                ProfileSecrets {
                    api_key: Some(r#"caller-"tokens\test-key"#.to_owned()),
                    ..Default::default()
                },
            )]
            .into_iter()
            .collect(),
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
            _llm: llm,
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

fn agent(actor: &str, conversation: &str) -> Caller {
    Caller {
        actor: actor.into(),
        conversation: Some(conversation.into()),
        ..Default::default()
    }
}

/// Main's own turn in one of the operator's chats.
fn main_in(conversation: &str) -> Caller {
    Caller {
        turn: Turn::Main,
        ..agent("main", conversation)
    }
}

/// A general background session's turn: actor `main` at depth 0, like Main.
fn background_session(conversation: &str) -> Caller {
    Caller {
        turn: Turn::Background,
        session: Some(conversation.into()),
        ..agent("main", conversation)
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
    for id in ["a-chat", "b-chat"] {
        sqlx::query(
            "INSERT INTO conversations (id,title,created_at,updated_at,kind,owner_id,source) \
             VALUES (?,?,'2026-10-01T00:00:00Z','2026-10-01T00:00:00Z','user','local','desktop')",
        )
        .bind(id)
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    }
    let in_a = agent("bronto", "a-chat");
    let main = main_in("desktop");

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
    for extra in [("authorization", signature)] {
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

    // A live token works unsigned and names the agent, whatever else it claims: a teammate
    // reads none of the operator's sessions.
    let (status, own) = env
        .unsigned(
            "live token, a session",
            Method::GET,
            "/api/sessions/a-chat",
            &[bearer(&live)],
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{own}");
    let (status, _) = env
        .unsigned(
            "live token, old header claims operator Main",
            Method::GET,
            "/api/sessions/b-chat",
            &[bearer(&live), old_header(&main)],
            None,
        )
        .await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "a teammate's token read a session by claiming Main"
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
    assert!(ids.is_empty(), "{ids:?}");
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

    support::server::write_artifact("caller_tokens.json", &json!(env.evidence));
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
                        Some(json!({"status": "submitted", "values": {"decision": "allow"}, "displayedCommand":item["payload"]["approval"]["command"]})),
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
        ..agent("bronto", "desktop")
    };
    let raptor = agent("raptor", "desktop");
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

/// The routes an agent's caller token may call (ADR 0063). Adding one is a reviewed decision: the
/// route must narrow the call to the agent (`RequestCaller`) or be harmless for any agent.
const AGENT_ROUTES: &[&str] = &[
    "GET /api/commands/v1/catalog",
    "GET /api/commands/v1/catalog/:command_id",
    "POST /api/commands/v1/invoke",
    "GET /api/sessions",
    "GET /api/agent-sessions",
    "GET /api/sessions/:id",
    "POST /api/images",
    "GET /api/runs",
    "POST /api/runs",
    "GET /api/runs/:id",
    "GET /api/runs/:id/wait",
    "GET /api/system/capabilities",
    "POST /api/agent-tools/:kind",
    "GET /api/agents",
    "POST /api/agents",
    "GET /api/agents/main",
    "POST /api/agents/:id/assign",
    "POST /api/agents/:id/handoff",
    "GET /api/agents/:id/runtime",
    "GET /api/tasks",
    "POST /api/tasks",
    "GET /api/tasks/:id",
    "PATCH /api/tasks/:id",
    "DELETE /api/tasks/:id",
    "POST /api/tasks/:id/dispatch",
    "GET /api/background-processes",
    "POST /api/background-processes",
    "GET /api/background-processes/:id",
    "GET /api/background-processes/:id/logs",
    "POST /api/background-processes/:id/wait",
    "POST /api/background-processes/:id/stop",
    "GET /api/spaces",
    "GET /api/spaces/build/repos",
    "GET /api/spaces/build/repos/:id/disk",
    "GET /api/spaces/build/sessions",
    "GET /api/spaces/build/sessions/:id",
    "PATCH /api/spaces/build/sessions/:id",
    "GET /api/spaces/build/sessions/:id/disk",
    "GET /api/spaces/research/projects",
    "GET /api/spaces/research/projects/:id",
    "POST /api/spaces/research/projects/:id/papers",
    "GET /api/spaces/research/experiments",
    "GET /api/spaces/research/experiments/:id",
    "PATCH /api/spaces/research/experiments/:id",
    "POST /api/spaces/research/experiments/:id/runs",
    "PATCH /api/spaces/research/runs/:id",
    "GET /api/spaces/office/pages",
    "POST /api/spaces/office/pages",
    "GET /api/spaces/office/pages/:id",
    "PATCH /api/spaces/office/pages/:id",
    "GET /api/spaces/design/files",
    "GET /api/spaces/design/files/:id",
    "GET /api/spaces/design/files/:id/frame",
];

/// The routes only Main's own caller token may call besides the operator (ADR 0064): read-only
/// system inspection and workspace management Main drives through the CLI. Adding one is a reviewed
/// decision: it must not let Main widen its own authority or read secrets.
const MAIN_ROUTES: &[&str] = &[
    "GET /api/dictation/capabilities",
    "GET /api/conversations",
    "POST /api/sessions/:id/reset",
    "GET /api/sessions/:id/runs",
    "GET /api/logs",
    "GET /api/metrics",
    "GET /api/metrics/prompt-cache",
    "GET /api/metrics/compare",
    "GET /api/metrics/bottlenecks",
    "GET /api/input-requests",
    "GET /api/background-runs",
    "POST /api/runs/:id/abort",
    "GET /api/system/summary",
    "GET /api/system/host-metrics",
    "GET /api/system/doctor",
    "GET /api/system/soul-memory",
    "GET /api/system/prompt",
    "GET /api/system/tools",
    "DELETE /api/agents/main",
    "GET /api/team-activity",
    "GET /api/team-activity/:id",
    "GET /api/agents/progress",
    "GET /api/attention",
    "GET /api/agent-loops",
    "GET /api/agent-loops/:id/runs",
    "DELETE /api/agents/:id",
    "POST /api/agents/:id/resume",
    "GET /api/agents/:id/memory",
    "GET /api/conversations/:id",
    "GET /api/conversations/:id/updates",
    "GET /api/conversations/:id/messages",
    "GET /api/dreams",
    "GET /api/dreams/pending-skill-reviews",
    "GET /api/dreams/skill-proposals",
    "GET /api/dreams/journal",
    "GET /api/dreams/records",
    "GET /api/dreams/records/:id/measurements",
    "GET /api/dreams/calibration",
    "GET /api/dreams/records/:id/cases",
    "GET /api/dreams/:id",
    "GET /api/dreams/:id/observations",
    "GET /api/pinned-instructions",
    "GET /api/traces",
    "GET /api/traces/:trace_id/spans/:span_id/context",
    "GET /api/traces/:trace_id",
    "GET /api/config",
    "PATCH /api/config",
    "GET /api/typesafe/connection",
    "GET /api/profiles",
    "GET /api/skills",
    "POST /api/skills",
    "GET /api/skill-catalog",
    "DELETE /api/skills/:name",
    "GET /api/mcp/status",
    "GET /api/spaces/catalog",
    "POST /api/spaces/:id/query",
    "GET /api/providers/:profile_id/models",
    "GET /api/providers/usage",
    "GET /api/providers/:profile_id/verify",
    "GET /api/providers/:profile_id/connection",
    "GET /api/providers/:profile_id/connect-oauth/status",
    "GET /api/version/check",
];

/// Callers that are not Main itself, though some share Main's actor id.
fn not_main() -> Vec<(&'static str, Caller)> {
    vec![
        ("teammate", agent("specialist", "a-chat")),
        (
            "delegate of Main",
            Caller {
                depth: 1,
                ..main_in("desktop")
            },
        ),
        ("Main inbox turn", agent("main", "inbox-main@desktop")),
    ]
}

/// A concrete path for a route pattern: each `:param` and `*rest` becomes a placeholder.
fn concrete(pattern: &str) -> String {
    pattern
        .split('/')
        .map(|segment| match segment.chars().next() {
            Some(':') => "zz-missing".to_owned(),
            Some('*') => "index.html".to_owned(),
            _ => segment.to_owned(),
        })
        .collect::<Vec<_>>()
        .join("/")
}

impl Env {
    /// Calls `route` with `token` and a placeholder path and body; true when admission let it
    /// through, false on `operator_only`. A 401 fails the test: the token must stay live.
    async fn admitted(
        &mut self,
        who: &str,
        route: &rushdino_server::api_routes::Route,
        token: &CallerToken,
    ) -> bool {
        let method = Method::from_bytes(route.method.as_bytes()).unwrap();
        let body = (method != Method::GET).then(|| json!({}));
        let (status, response) = self
            .unsigned(
                &format!("{who} on {} {}", route.method, route.path),
                method,
                &concrete(route.path),
                &[bearer(token)],
                body,
            )
            .await;
        assert_ne!(
            status,
            StatusCode::UNAUTHORIZED,
            "{who} on {} {}: {response}",
            route.method,
            route.path
        );
        let refused =
            (status, &response["error"]) == (StatusCode::FORBIDDEN, &json!("operator_only"));
        assert!(
            refused || response["error"] != "operator_only",
            "{who} on {} {}: {status} {response}",
            route.method,
            route.path
        );
        !refused
    }
}

/// Three tiers (ADR 0063, 0064): every registered route is the operator's, Main's or on the
/// reviewed agent list, so a new route is the operator's until someone marks it. Any caller token
/// gets `operator_only` from each operator route (events, settings, credentials included)
/// and from an unknown path; only Main's own token passes admission on a Main route, and a
/// teammate, a delegate, or an inbox turn gets
/// `operator_only` there; every token passes on each agent route.
#[tokio::test]
async fn a_caller_token_reaches_only_the_reviewed_agent_routes() {
    use rushdino_server::api_routes::{Access, ROUTES};

    let home = tempfile::tempdir().unwrap();
    let mut env = Env::start(home.path()).await;
    let marked = |access: Access| -> Vec<String> {
        ROUTES
            .iter()
            .filter(|route| route.access == access)
            .map(|route| format!("{} {}", route.method, route.path))
            .collect()
    };
    assert_eq!(
        marked(Access::Agent),
        AGENT_ROUTES,
        "a route was opened to agents or closed to them; review it and update AGENT_ROUTES"
    );
    assert_eq!(
        marked(Access::Main),
        MAIN_ROUTES,
        "a route was opened to Main or closed to it; review it and update MAIN_ROUTES"
    );
    let mut seen = std::collections::HashSet::new();
    for route in ROUTES {
        assert!(
            seen.insert((route.method, route.path)),
            "{} {} is listed twice",
            route.method,
            route.path
        );
    }

    let walked: Vec<_> = ROUTES
        .iter()
        .filter(|route| route.path != "/healthz")
        .collect();
    assert!(walked.len() > 120, "only {} routes walked", walked.len());

    // Negative first: callers that are not Main reach agent routes only.
    let teammate = env.token(agent("specialist", "a-chat"));
    for route in &walked {
        let admitted = env.admitted("teammate", route, &teammate).await;
        assert_eq!(
            admitted,
            route.access == Access::Agent,
            "teammate on {} {}",
            route.method,
            route.path
        );
    }
    for (who, caller) in not_main() {
        let token = env.token(caller);
        for route in walked
            .iter()
            .filter(|route| route.access != Access::Operator)
        {
            let admitted = env.admitted(who, route, &token).await;
            assert_eq!(
                admitted,
                route.access == Access::Agent,
                "{who} on {} {}",
                route.method,
                route.path
            );
        }
    }

    // A background session, though actor `main` at depth 0, is not Main: it gets `operator_only`
    // on every Main route and `read_only` on every agent route that writes.
    let background = env.token(background_session("bg-review"));
    for route in walked
        .iter()
        .filter(|route| route.access != Access::Operator)
    {
        let method = Method::from_bytes(route.method.as_bytes()).unwrap();
        let reads = rushdino_server::api_routes::reads(&method, route.path);
        let body = (method != Method::GET).then(|| json!({}));
        let (status, response) = env
            .unsigned(
                &format!("background session on {} {}", route.method, route.path),
                method,
                &concrete(route.path),
                &[bearer(&background)],
                body,
            )
            .await;
        let refusal = match (route.access, reads) {
            (Access::Agent, true) => None,
            (Access::Agent, false) => Some("read_only"),
            _ => Some("operator_only"),
        };
        match refusal {
            Some(code) => assert_eq!(
                (status, &response["error"]),
                (StatusCode::FORBIDDEN, &json!(code)),
                "background session on {} {}",
                route.method,
                route.path
            ),
            None => {
                assert_ne!(status, StatusCode::UNAUTHORIZED, "{}", route.path);
                for code in ["read_only", "operator_only"] {
                    assert_ne!(response["error"], code, "{} {}", route.method, route.path);
                }
            }
        }
    }
    let read_posts: Vec<_> = walked
        .iter()
        .filter(|route| route.method == "POST" && route.access == Access::Agent)
        .filter(|route| rushdino_server::api_routes::reads(&Method::POST, route.path))
        .map(|route| route.path)
        .collect();
    assert_eq!(
        read_posts,
        ["/api/commands/v1/invoke", "/api/agent-tools/:kind"],
        "a POST a background session may call was added; review it"
    );

    // Main's own token reaches Main and agent routes, never an operator route.
    let main = env.token(main_in("desktop"));
    for route in &walked {
        let admitted = env.admitted("Main", route, &main).await;
        assert_eq!(
            admitted,
            route.access != Access::Operator,
            "Main on {} {}",
            route.method,
            route.path
        );
    }

    for token in [&teammate, &main] {
        let (status, response) = env
            .unsigned(
                "token on an unknown path",
                Method::GET,
                "/api/no-such-route",
                &[bearer(token)],
                None,
            )
            .await;
        assert_eq!(
            (status, &response["error"]),
            (StatusCode::FORBIDDEN, &json!("operator_only"))
        );
    }
    let (status, _) = env.api.call(Method::GET, "/api/config", None).await;
    assert_eq!(status, StatusCode::OK, "the operator still reaches them");
    support::server::write_artifact("caller_token_routes.json", &json!(env.evidence));
}

/// Main manages the workspace from its shell but never widens its own authority (ADR 0064): it
/// reads the config with secrets redacted, changes only the keys Main may set, never touches
/// credentials.
#[tokio::test]
async fn main_manages_the_workspace_but_never_widens_its_own_authority() {
    let home = tempfile::tempdir().unwrap();
    let mut env = Env::start(home.path()).await;
    let pool = support::server::open_db(home.path()).await;
    for id in ["a-chat", "b-chat"] {
        sqlx::query(
            "INSERT INTO conversations (id,title,created_at,updated_at,kind,owner_id,source) \
             VALUES (?,?,'2026-10-01T00:00:00Z','2026-10-01T00:00:00Z','user','local','desktop')",
        )
        .bind(id)
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    }
    let mut config = AppConfig::load_from_path(&env.state.config_path).unwrap();
    config.mcp_servers = vec![rushdino_common::config::McpServerConfig {
        name: "docs".into(),
        url: "http://127.0.0.1:9/mcp".into(),
        auth_header: Some("Bearer mcp-s3cret".into()),
    }];
    config.save_to_path(&env.state.config_path).unwrap();
    let config_path = env.state.config_path.clone();
    let on_disk = || AppConfig::load_from_path(&config_path).unwrap();
    let before = serde_json::to_value(on_disk()).unwrap();

    // Negative first: another agent's token is refused the config outright.
    let teammate = env.token(agent("specialist", "a-chat"));
    for (method, body) in [
        (Method::GET, None),
        (
            Method::PATCH,
            Some(json!({"dreaming": {"idle_minutes": 5}})),
        ),
    ] {
        let (status, refused) = env
            .unsigned(
                "teammate on config",
                method,
                "/api/config",
                &[bearer(&teammate)],
                body,
            )
            .await;
        assert_eq!(
            (status, &refused["error"]),
            (StatusCode::FORBIDDEN, &json!("operator_only"))
        );
    }

    // Main's token never changes what bounds it, nor reads or writes credentials.
    let main = env.token(main_in("desktop"));
    for patch in [
        json!({"security": {"allowed_origins": ["https://evil.example"]}}),
        json!({"agent": {"jev": true}}),
        json!({"profiles": [{"id": "offline", "name": "offline", "provider_kind": "openai",
            "auth_method": "apikey", "base_url": "https://evil.example"}]}),
        json!({"mcp_servers": []}),
        json!({"openai_api_key": "sk-main"}),
        json!({"dreaming": {"idle_minutes": 5}, "limits": {"consecutive_failures_before_pause": 999}}),
    ] {
        let (status, refused) = env
            .unsigned(
                "Main sets a guarded key",
                Method::PATCH,
                "/api/config",
                &[bearer(&main)],
                Some(patch.clone()),
            )
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{patch}: {refused}");
        assert!(
            refused["error"]
                .as_str()
                .unwrap_or_default()
                .contains("operator"),
            "{refused}"
        );
    }
    assert_eq!(
        serde_json::to_value(on_disk()).unwrap(),
        before,
        "a refused change was saved"
    );
    for (method, body) in [
        (Method::GET, None),
        (
            Method::PATCH,
            Some(json!({"openai_api_key": "sk-main", "api_secret": "x"})),
        ),
    ] {
        let (status, refused) = env
            .unsigned(
                "Main on credentials",
                method,
                "/api/credentials",
                &[bearer(&main)],
                body,
            )
            .await;
        assert_eq!(
            (status, &refused["error"]),
            (StatusCode::FORBIDDEN, &json!("operator_only"))
        );
    }

    // Main's own shell reads the config with secrets redacted; the operator still sees them.
    let read =
        support::shell_run::call_from_main_shell(&env.api, Method::GET, "/api/config", json!(null))
            .await;
    assert_eq!(read["mcp_servers"][0]["auth_header"], "***", "{read}");
    assert_eq!(read["mcp_servers"][0]["url"], "http://127.0.0.1:9/mcp");
    assert!(!read.to_string().contains("mcp-s3cret"), "{read}");
    let operator = env.api.get("/api/config").await;
    assert_eq!(
        operator["mcp_servers"][0]["auth_header"],
        "Bearer mcp-s3cret"
    );

    // ... and changes a key Main may set; the answer is redacted too.
    let (status, changed) = env
        .unsigned(
            "Main sets a working key",
            Method::PATCH,
            "/api/config",
            &[bearer(&main)],
            Some(json!({"dreaming": {"idle_minutes": 45}})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{changed}");
    assert!(!changed.to_string().contains("mcp-s3cret"), "{changed}");
    assert_eq!(on_disk().dreaming.idle_minutes, 45);

    // Main manages sessions: another agent's turn never reaches Main's routes.
    let (status, runs) = env
        .unsigned(
            "Main reads a session's runs",
            Method::GET,
            "/api/sessions/a-chat/runs",
            &[bearer(&main)],
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{runs}");

    for path in ["/api/skills"] {
        let (status, listed) = env
            .unsigned("Main lists", Method::GET, path, &[bearer(&main)], None)
            .await;
        assert_eq!(status, StatusCode::OK, "{path}: {listed}");
    }

    // Main reads non-secret system telemetry, traces, logs, team state, profiles, and MCP status
    // without exposing secrets, while teammates and SSE streams stay blocked.
    for path in [
        "/api/system/summary",
        "/api/system/doctor",
        "/api/metrics",
        "/api/metrics/prompt-cache",
        "/api/logs",
        "/api/traces",
        "/api/attention",
        "/api/team-activity",
        "/api/profiles",
        "/api/mcp/status",
    ] {
        let (status, body) = env
            .unsigned(
                "Main system read",
                Method::GET,
                path,
                &[bearer(&main)],
                None,
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{path}: {body}");
        assert!(
            !body.to_string().contains("mcp-s3cret"),
            "{path} leaked secret: {body}"
        );
    }

    for path in [
        "/api/system/summary",
        "/api/metrics",
        "/api/logs",
        "/api/traces",
        "/api/attention",
    ] {
        let (status, refused) = env
            .unsigned(
                "teammate on Main system read",
                Method::GET,
                path,
                &[bearer(&teammate)],
                None,
            )
            .await;
        assert_eq!(
            (status, &refused["error"]),
            (StatusCode::FORBIDDEN, &json!("operator_only")),
            "{path}: {refused}"
        );
    }

    let (status, refused) = env
        .unsigned(
            "Main on SSE stream",
            Method::GET,
            "/api/conversations/a-chat/events",
            &[bearer(&main)],
            None,
        )
        .await;
    assert_eq!(
        (status, &refused["error"]),
        (StatusCode::FORBIDDEN, &json!("operator_only"))
    );

    support::server::write_artifact("caller_token_main_routes.json", &json!(env.evidence));
}

impl Env {
    /// The user messages of session `id`, once at least `count` are stored.
    async fn user_messages(&self, id: &str, count: usize) -> Vec<String> {
        for _ in 0..150 {
            let detail = self.api.get(&format!("/api/sessions/{id}")).await;
            let said: Vec<String> = detail["messages"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|message| message["role"] == "user")
                .filter_map(|message| message["content"].as_str().map(str::to_owned))
                .collect();
            if said.len() >= count {
                return said;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("session {id} never held {count} user messages");
    }
}

fn run_ids(listed: &Value) -> Vec<String> {
    listed["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|run| run["id"].as_str().map(str::to_owned))
        .collect()
}

/// Only Main (and the operator) starts a turn (ADR 0064): any other token (a teammate, a
/// delegate, an inbox turn) gets 403 `turn_forbidden` wherever it aims, the operator's desktop
/// chat and general sessions included; a background session gets `read_only`. A turn Main starts
/// is stored as Main's words, never as the user's. Sessions and runs follow one rule: Main and the
/// operator read all; any other agent none; the rest answer not found.
#[tokio::test]
async fn only_main_starts_a_turn_and_reads_the_operator_s_general_sessions_and_runs() {
    let home = tempfile::tempdir().unwrap();
    let mut env = Env::start(home.path()).await;
    let pool = support::server::open_db(home.path()).await;
    for id in ["a-chat", "b-chat"] {
        sqlx::query(
            "INSERT INTO conversations (id,title,created_at,updated_at,kind,owner_id,source) \
             VALUES (?,?,'2026-10-01T00:00:00Z','2026-10-01T00:00:00Z','user','local','desktop')",
        )
        .bind(id)
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    }
    // The operator opens a general session alongside Main.
    let side = env
        .api
        .post(
            "/api/conversations",
            json!({"title": "Side work", "source": "session"}),
        )
        .await["id"]
        .as_str()
        .expect("session id")
        .to_owned();
    for (run, conversation) in [
        ("run-general", side.as_str()),
        ("run-a", "a-chat"),
        ("run-b", "b-chat"),
    ] {
        sqlx::query(
            "INSERT INTO runtime_runs (id,kind,state,session_id,conversation_id,title,provider,model, \
             created_at,updated_at) VALUES (?,'assistant','completed',?,?,'done','test','test', \
             '2026-10-01T00:00:00Z','2026-10-01T00:00:00Z')",
        )
        .bind(run)
        .bind(conversation)
        .bind(conversation)
        .execute(&pool)
        .await
        .unwrap();
    }
    let runs_in = |pool: sqlx::SqlitePool, conversations: [String; 2]| async move {
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM runtime_runs WHERE conversation_id IN (?,?) OR session_id IN (?,?)",
        )
        .bind(&conversations[0])
        .bind(&conversations[1])
        .bind(&conversations[0])
        .bind(&conversations[1])
        .fetch_one(&pool)
        .await
        .unwrap()
    };
    let operator_chats = || [String::from("desktop"), side.clone()];
    let before = runs_in(pool.clone(), operator_chats()).await;

    // Negative first: no token but Main's starts a turn, wherever it aims.
    let mut refused_callers = not_main();
    refused_callers.extend([
        (
            "teammate in its inbox",
            agent("specialist", "inbox-specialist@desktop"),
        ),
        (
            "delegate of a teammate for the desktop chat",
            Caller {
                depth: 1,
                root_conversation: Some("desktop".into()),
                ..agent("stego", "delegate-stego-1")
            },
        ),
    ]);
    let aims = [
        ("the desktop chat by default", json!({"message": "Ship it"})),
        (
            "the desktop chat",
            json!({"message": "Ship it", "conversationId": "desktop"}),
        ),
        (
            "a general session",
            json!({"message": "Ship it", "conversationId": side}),
        ),
        (
            "another session",
            json!({"message": "Ship it", "conversationId": "b-chat"}),
        ),
    ];
    for (who, caller) in refused_callers {
        let token = env.token(caller);
        for (aim, body) in &aims {
            // Keep the authorization matrix within production's two admissions per second.
            tokio::time::sleep(Duration::from_millis(550)).await;
            let (status, refused) = env
                .unsigned(
                    &format!("{who} starts a turn in {aim}"),
                    Method::POST,
                    "/api/runs",
                    &[bearer(&token)],
                    Some(body.clone()),
                )
                .await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{who} in {aim}: {refused}");
            assert_eq!(refused["code"], "turn_forbidden", "{who} in {aim}");
            assert!(
                refused["error"]
                    .as_str()
                    .unwrap_or_default()
                    .contains("message_agent"),
                "{refused}"
            );
        }
    }
    assert_eq!(
        runs_in(pool.clone(), operator_chats()).await,
        before,
        "a refused start queued a run"
    );
    let stored: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM messages WHERE conversation_id IN ('desktop', ?)")
            .bind(&side)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(stored, 0, "a refused start stored a message");

    // Main starts turns in the desktop chat and a general session, as Main's words.
    let main = env.token(main_in("desktop"));
    let (status, started) = env
        .unsigned(
            "Main starts a turn in a general session",
            Method::POST,
            "/api/runs",
            &[bearer(&main)],
            Some(json!({"message": "Summarize the notes", "conversationId": side})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{started}");
    assert_eq!(started["conversationId"], side.as_str(), "{started}");
    assert_eq!(started["title"], "Summarize the notes", "{started}");
    let said = env.user_messages(&side, 1).await;
    assert_ne!(
        said[0], "Summarize the notes",
        "Main's words passed as the user's"
    );
    assert!(
        said[0].starts_with("[Started by agent main, not the user]")
            && said[0].ends_with("Summarize the notes"),
        "{said:?}"
    );
    let (status, started) = env
        .unsigned(
            "Main starts a turn in the desktop chat",
            Method::POST,
            "/api/runs",
            &[bearer(&main)],
            Some(json!({"message": "Check the inbox"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{started}");
    assert_eq!(started["conversationId"], "desktop", "{started}");
    // The operator's own words stay as typed.
    let (status, started) = env
        .api
        .call(
            Method::POST,
            "/api/runs",
            Some(json!({"message": "Operator words", "conversationId": side})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{started}");
    let said = env.user_messages(&side, 2).await;
    assert_eq!(said[1], "Operator words", "{said:?}");

    // A background session starts no turn either: it only reads.
    let background = env.token(background_session("bg-review"));
    for (aim, body) in &aims {
        let (status, refused) = env
            .unsigned(
                &format!("background session starts a turn in {aim}"),
                Method::POST,
                "/api/runs",
                &[bearer(&background)],
                Some(body.clone()),
            )
            .await;
        assert_eq!(
            (status, &refused["error"]),
            (StatusCode::FORBIDDEN, &json!("read_only")),
            "{aim}: {refused}"
        );
    }

    // Sessions and runs (one rule): an agent other than Main reads none of them; the operator's
    // sessions and their runs are not found.
    let general_sessions = ["desktop".to_owned(), side.clone()];
    let mut outside: Vec<(&str, Caller)> = not_main();
    outside.extend([
        (
            "teammate in its inbox",
            agent("specialist", "inbox-specialist@desktop"),
        ),
        ("background session", background_session("bg-review")),
    ]);
    for (who, caller) in outside {
        let token = env.token(caller);
        let (status, listed) = env
            .unsigned(
                &format!("{who} lists runs"),
                Method::GET,
                "/api/runs?limit=200",
                &[bearer(&token)],
                None,
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{who}: {listed}");
        assert_eq!(run_ids(&listed), Vec::<String>::new(), "{who}: {listed}");
        let (status, listed) = env
            .unsigned(
                &format!("{who} lists sessions"),
                Method::GET,
                "/api/sessions",
                &[bearer(&token)],
                None,
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{who}: {listed}");
        assert_eq!(listed["items"], json!([]), "{who}: {listed}");
        let mut hidden: Vec<String> = ["run-general", "run-a", "run-b"]
            .iter()
            .flat_map(|run| {
                [
                    format!("/api/runs/{run}"),
                    format!("/api/runs/{run}/wait?timeoutMs=10"),
                ]
            })
            .collect();
        hidden.extend(
            general_sessions
                .iter()
                .chain([&"a-chat".to_owned()])
                .map(|session| format!("/api/sessions/{session}")),
        );
        for path in hidden {
            let (status, body) = env
                .unsigned(
                    &format!("{who} opens {path}"),
                    Method::GET,
                    &path,
                    &[bearer(&token)],
                    None,
                )
                .await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{who} {path}: {body}");
        }
    }

    // Main and the operator see every run.
    for (who, token) in [("Main", Some(&main)), ("operator", None)] {
        let headers: Vec<_> = token.map(bearer).into_iter().collect();
        let listed = match token {
            Some(_) => {
                env.unsigned(
                    &format!("{who} lists runs"),
                    Method::GET,
                    "/api/runs?limit=200",
                    &headers,
                    None,
                )
                .await
                .1
            }
            None => env.api.get("/api/runs?limit=200").await,
        };
        let ids = run_ids(&listed);
        for run in ["run-general", "run-a", "run-b"] {
            assert!(
                ids.contains(&run.to_owned()),
                "{who} misses {run}: {listed}"
            );
        }
        if token.is_some() {
            let (status, body) = env
                .unsigned(
                    &format!("{who} waits on a run"),
                    Method::GET,
                    "/api/runs/run-b/wait?timeoutMs=10",
                    &headers,
                    None,
                )
                .await;
            assert_eq!(status, StatusCode::OK, "{who}: {body}");
        }
    }
    support::server::write_artifact("caller_token_run_scope.json", &json!(env.evidence));
}

/// The shell of a real background session (started as the UI does, run by the background-session
/// runner) carries a token that is not Main's (ADR 0013, 0064): a Main route, `run start`, an
/// inbox message and a catalog write are refused, the operator's general sessions stay hidden, and
/// its reads (machine status, its own recall) still work.
#[tokio::test]
async fn a_real_background_session_s_shell_only_reads_and_is_never_main() {
    let home = tempfile::tempdir().unwrap();
    let env = Env::start(home.path()).await;
    let out = tempfile::tempdir().unwrap();
    let calls: [(&str, &str, &str, Option<Value>); 8] = [
        (
            "catalog_read",
            "POST",
            "/api/commands/v1/invoke",
            Some(json!({
                "protocolVersion": 1,
                "commandId": "system.status",
                "contractVersion": 1,
                "requestId": "background-read-1",
                "arguments": {},
            })),
        ),
        ("config", "GET", "/api/config", None),
        ("skills", "GET", "/api/skills", None),
        (
            "run_start",
            "POST",
            "/api/runs",
            Some(json!({"message": "Ship it", "conversationId": "desktop"})),
        ),
        (
            "inbox",
            "POST",
            "/api/agent-tools/inbox",
            Some(json!({"args": {"action": "send", "to": "main", "message": "hi"}})),
        ),
        (
            "catalog_write",
            "POST",
            "/api/commands/v1/invoke",
            Some(json!({
                "protocolVersion": 1,
                "commandId": "files.write",
                "contractVersion": 1,
                "requestId": "background-write-1",
                "arguments": {"path": "x.txt", "content": "x"},
            })),
        ),
        ("sessions", "GET", "/api/sessions", None),
        (
            "recall",
            "POST",
            "/api/agent-tools/history",
            Some(json!({"args": {"action": "search", "query": "anything"}})),
        ),
    ];
    let mut script = Vec::new();
    for (name, method, path, body) in &calls {
        let data = match body {
            Some(body) => {
                let file = out.path().join(format!("{name}.request"));
                std::fs::write(&file, body.to_string()).unwrap();
                format!(
                    "-H 'content-type: application/json' --data-binary @{}",
                    file.display()
                )
            }
            None => String::new(),
        };
        script.push(format!(
            "curl -sS -X {method} -H \"x-rushdino-caller-token: $RUSHDINO_CALLER_TOKEN\" {data} \
             -o {dir}/{name}.json -w '%{{http_code}}' {base}{path} > {dir}/{name}.status",
            dir = out.path().display(),
            base = env.api.base,
        ));
    }
    let steps = json!({"steps": [[{"tool": "bash", "args": {"command": script.join("; ")}}]]});
    let (status, run) = env
        .api
        .call(
            Method::POST,
            "/api/background-runs",
            Some(
                json!({"message": steps.to_string(), "title": "Review", "kind": "machine_review"}),
            ),
        )
        .await;
    assert!(status.is_success(), "{run}");
    let id = run["id"].as_str().expect("run id");
    // Without the fence the risk check asks about the command; the operator allows it.
    let mut done = Value::Null;
    for _ in 0..600 {
        let pending = env.api.get("/api/input-requests").await;
        for card in pending["items"].as_array().into_iter().flatten() {
            let (status, answered) = env
                .api
                .call(
                    Method::POST,
                    &format!(
                        "/api/input-requests/{}",
                        card["requestId"].as_str().expect("request id")
                    ),
                    Some(json!({"status": "submitted", "values": {"decision": "allow"}, "displayedCommand":card["payload"]["approval"]["command"]})),
                )
                .await;
            assert!(status.is_success(), "{answered}");
        }
        done = env
            .api
            .get(&format!(
                "/api/runs/{id}/wait?timeoutMs=200&requireTerminal=true"
            ))
            .await;
        if matches!(
            done["state"].as_str(),
            Some("completed" | "failed" | "aborted")
        ) {
            break;
        }
    }
    assert_eq!(done["state"], "completed", "{done}");
    let answer = |name: &str| {
        let status = std::fs::read_to_string(out.path().join(format!("{name}.status")))
            .unwrap_or_else(|_| panic!("the shell made the {name} call"));
        let body = std::fs::read_to_string(out.path().join(format!("{name}.json"))).unwrap();
        let body: Value = serde_json::from_str(&body).unwrap_or(Value::String(body));
        (status.trim().parse::<u16>().unwrap(), body)
    };
    let mut evidence = json!({});
    for (name, ..) in &calls {
        evidence[name] = json!(answer(name));
    }
    support::server::write_artifact("caller_token_background_session.json", &evidence);

    // Negative first: nothing Main's, nothing that writes.
    for name in ["config", "skills"] {
        let (status, body) = answer(name);
        assert_eq!(
            (status, &body["error"]),
            (403, &json!("operator_only")),
            "{name}"
        );
    }
    let (status, body) = answer("run_start");
    assert_eq!(
        (status, &body["error"]),
        (403, &json!("read_only")),
        "{body}"
    );
    let (status, body) = answer("inbox");
    assert_eq!(status, 403, "{body}");
    assert_eq!(body["code"], "read_only", "{body}");
    // The catalog hides a command whose capability a background session does not hold.
    let (status, body) = answer("catalog_write");
    assert_eq!(
        (status, &body["error"]["code"]),
        (404, &json!("unknown_command")),
        "{body}"
    );
    let desktop_runs: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM runtime_runs WHERE conversation_id='desktop' OR session_id='desktop'",
    )
    .fetch_one(env.state.pool().as_ref())
    .await
    .unwrap();
    assert_eq!(desktop_runs, 0, "the background session started a turn");

    // It still reads: no general session is listed (its own neither), and recall answers.
    let (status, body) = answer("sessions");
    assert_eq!((status, &body["items"]), (200, &json!([])), "{body}");
    let (status, body) = answer("recall");
    assert_eq!(status, 200, "{body}");
    let (status, body) = answer("catalog_read");
    assert_eq!((status, &body["error"]), (200, &Value::Null), "{body}");
}

/// A caller token never opens the web listener and never is a browser session; a browser session
/// never authenticates on the API listener and adds nothing to a token (ADR 0063).
#[tokio::test]
async fn caller_tokens_and_browser_sessions_never_stand_in_for_each_other() {
    let home = tempfile::tempdir().unwrap();
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).expect("home");
    let config = AppConfig::load_from_path(&home.path().join("config.toml")).expect("config");
    let credentials = CredentialsConfig {
        api_secret: Some(SECRET.to_owned()),
        ..Default::default()
    };
    let (app, state) = support::build_test_app_with_state(home.path(), config, credentials).await;
    let api = support::signed::OwnedServer::start(app.clone()).await;
    let web_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let web_port = web_listener.local_addr().unwrap().port();
    let mut web_config = state.config().web.clone();
    web_config.port = web_port;
    let web_app =
        rushdino_server::web_host::router(app, &web_config, state.browser_sessions.clone())
            .expect("web app");
    let (_stop_web, stopped_web) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(std::future::IntoFuture::into_future(
        axum::serve(web_listener, web_app).with_graceful_shutdown(async {
            let _ = stopped_web.await;
        }),
    ));

    let token = support::caller_token(&state, agent("specialist", "a-chat"));
    let session = support::browser_session(&state, web_port).await;
    let client = reqwest::Client::new();
    let web = |path: &str| client.get(format!("http://127.0.0.1:{web_port}{path}"));
    let on_api = |path: &str| client.get(format!("{}{path}", api.base));
    let status = |request: reqwest::RequestBuilder| async move {
        request.send().await.expect("request").status()
    };

    for (case, request) in [
        (
            "caller token on the web listener",
            web("/api/sessions").header(CALLER_TOKEN_HEADER, token.secret()),
        ),
        (
            "caller token as a browser session",
            web("/api/sessions").header("x-rushdino-session", token.secret()),
        ),
        (
            "browser session with a caller token on the web listener",
            web("/api/sessions")
                .header("x-rushdino-session", &session)
                .header(CALLER_TOKEN_HEADER, token.secret()),
        ),
        (
            "browser session on the API listener",
            on_api("/api/sessions").header("x-rushdino-session", &session),
        ),
        (
            "browser session as a caller token",
            on_api("/api/sessions").header(CALLER_TOKEN_HEADER, &session),
        ),
        (
            "cookie alone on the web listener",
            web("/api/sessions").header("cookie", format!("rushdino_session_{web_port}={session}")),
        ),
    ] {
        assert_eq!(status(request).await, StatusCode::UNAUTHORIZED, "{case}");
    }
    let response = on_api("/api/config")
        .header("x-rushdino-session", &session)
        .header(CALLER_TOKEN_HEADER, token.secret())
        .send()
        .await
        .unwrap();
    assert_eq!(
        response.status(),
        StatusCode::FORBIDDEN,
        "a browser session adds no operator authority to an agent's token"
    );
    // This auth-only fixture has no provider; use a core-owned route for positive controls.
    assert_eq!(
        status(web("/api/background-processes").header("x-rushdino-session", &session)).await,
        StatusCode::OK,
        "the session works on its own listener"
    );
    assert_eq!(
        status(on_api("/api/background-processes").header(CALLER_TOKEN_HEADER, token.secret()))
            .await,
        StatusCode::OK,
        "the token works on the API listener"
    );
}

#[tokio::test]
async fn review_reference_belongs_to_direct_http_grants_not_main_relays() {
    let home = tempfile::tempdir().unwrap();
    let mut env = Env::start(home.path()).await;
    let pool = support::server::open_db(home.path()).await;
    sqlx::query("INSERT INTO messages (id,conversation_id,role,content,created_at) VALUES ('reference-proposal','desktop','assistant','Proposed targets: A and B.','2000-01-01')")
        .execute(&pool).await.unwrap();
    let grant = "I approve the proposed targets. Reply Ready without tools.";
    let (status, direct) = env
        .api
        .call(
            Method::POST,
            "/api/runs",
            Some(json!({"conversationId":"desktop","message":grant})),
        )
        .await;
    assert!(status.is_success(), "{status}: {direct}");
    let direct_id = direct["id"].as_str().unwrap();
    let snapshot: String =
        sqlx::query_scalar("SELECT review_reference_json FROM runtime_runs WHERE id=?")
            .bind(direct_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    let captured: Value = serde_json::from_str(&snapshot).unwrap();
    assert_eq!(captured["reference_only"], true);
    assert!(captured["messages"]
        .as_array()
        .unwrap()
        .iter()
        .any(|m| m["id"] == "reference-proposal"));
    sqlx::query("INSERT INTO messages (id,conversation_id,role,content,created_at) VALUES ('later-backdated-reference','desktop','assistant','Different target inserted after consent.','1900-01-01')")
        .execute(&pool).await.unwrap();
    let saved: String =
        sqlx::query_scalar("SELECT review_reference_json FROM runtime_runs WHERE id=?")
            .bind(direct_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(saved, snapshot);
    let main = env.token(Caller {
        actor: "main".into(),
        session: Some("desktop".into()),
        conversation: Some("desktop".into()),
        run: Some(direct_id.into()),
        turn: Turn::Main,
        permission_task: Some(grant.into()),
        ..Default::default()
    });
    let (status, relayed) = env
        .unsigned(
            "Main relay must not inherit operator reference",
            Method::POST,
            "/api/runs",
            &[bearer(&main)],
            Some(json!({"conversationId":"desktop","message":grant})),
        )
        .await;
    assert!(status.is_success(), "{status}: {relayed}");
    let reference: Option<String> =
        sqlx::query_scalar("SELECT review_reference_json FROM runtime_runs WHERE id=?")
            .bind(relayed["id"].as_str().unwrap())
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(reference.is_none());
    let credential = r#"caller-"tokens\test-key"#;
    sqlx::query("INSERT INTO messages (id,conversation_id,role,content,created_at) VALUES ('secret-reference','desktop','user',?,?)")
        .bind(credential).bind(chrono::Utc::now().to_rfc3339()).execute(&pool).await.unwrap();
    let (status, redacted) = env
        .api
        .call(
            Method::POST,
            "/api/runs",
            Some(json!({"conversationId":"desktop","message":"Reply Ready without tools."})),
        )
        .await;
    assert!(status.is_success(), "{status}: {redacted}");
    let snapshot: String =
        sqlx::query_scalar("SELECT review_reference_json FROM runtime_runs WHERE id=?")
            .bind(redacted["id"].as_str().unwrap())
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(
        !snapshot.contains(credential),
        "secret duplicated in review snapshot"
    );
    let snapshot: Value = serde_json::from_str(&snapshot).unwrap();
    assert_eq!(snapshot["status"], "unavailable");
    assert_eq!(snapshot["reason"], "redacted_context");
}
