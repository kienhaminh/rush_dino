//! Jev pins the explicit instructions the user gives in a follow-up, in the scope where they
//! were said, and a newer one on the same attribute supersedes the older (ADR 0035, #314).
//!
//! The server runs as a child process with `TYPESAFE_ENDPOINT` pointed at a mock Jev, which
//! rates a follow-up as an instruction when it contains `FROM NOW ON`, and names the attribute
//! an instruction about a language or about tabs sets, holding its answer about one marked
//! `SLOWLY` until the test releases it.
//!
//! Failure scenarios this E2E guards:
//! - an explicit instruction in a follow-up is never pinned, or is pinned reworded;
//! - a one-off follow-up is pinned;
//! - quoted third-party text is pinned as the user's words;
//! - a newer instruction on the same attribute leaves the older one active;
//! - Jev judging an older instruction after a newer one, or after the user edited the pin,
//!   lets the older win the key;
//! - a pin from a Project follow-up is timed when Jev answers, so it takes the key from a pin
//!   the user set in the Project meanwhile (a pin timed when the follow-up is committed, a few
//!   milliseconds after it was stored, is not caught: see docs/tech-debt.md);
//! - a manual pin is timed when Jev named its attribute, so it takes the key from a pin the
//!   user sent after it, or its response does not say it landed already superseded;
//! - Jev judging an older instruction after the user removed the newer one brings the
//!   replaced instruction back;
//! - an instruction sent to a Project is pinned globally, or one said in Main lands in a
//!   Project;
//! - a pin loses the conversation and user message it came from;
//! - a follow-up of only quoted text asks Jev to name an attribute for nobody's words;
//! - a follow-up is still judged as a correction in the foreground.
//!
//! Writes `$CARGO_TARGET_TMPDIR/pinned_detection.json`.
use std::sync::{Arc, Mutex};

use tokio::sync::Semaphore;

use axum::{Json, Router, extract::State, routing::post};
use rushdino_common::{
    AppConfig, CredentialsConfig,
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
};
use serde_json::{Value, json};

use crate::support::{
    server::{ServerProcess, open_db, start_server_with_env, wait_until, write_artifact},
    signed::{OwnedServer, Signed},
    tool_llm::{Llm, serve_llm},
};

const SECRET: &str = "pinned-detection-secret";
const JEV_KEY: &str = "pinned-detection-key";

type Seen = Arc<Mutex<Vec<Value>>>;

/// The mock Jev's requests, and the releases its answers about `SLOWLY` instructions wait for.
#[derive(Clone)]
struct Jev {
    seen: Seen,
    slow: Arc<Semaphore>,
}

/// The option key whose description starts with `attribute`, or `none`.
fn option_for(criteria: &Value, attribute: &str) -> String {
    criteria
        .as_object()
        .into_iter()
        .flatten()
        .find(|(_, description)| {
            description
                .as_str()
                .is_some_and(|text| text.starts_with(&format!("{attribute}:")))
        })
        .map_or_else(|| "none".to_owned(), |(key, _)| key.clone())
}

async fn jev(State(jev): State<Jev>, Json(request): Json<Value>) -> Json<Value> {
    jev.seen.lock().unwrap().push(request.clone());
    let questions = &request["questions"];
    let follow_up = request["state"]["follow_up"].as_str().unwrap_or_default();
    let answers = if questions["instruction"].is_object() {
        let chance = if follow_up.contains("FROM NOW ON") {
            0.9
        } else {
            0.05
        };
        json!({"instruction": {"type": "noul", "noul": chance}})
    } else if questions["attribute"].is_object() {
        let instruction = request["state"]["instruction"].as_str().unwrap_or_default();
        let attribute = if instruction.contains("Vietnamese") || instruction.contains("English") {
            "response language"
        } else if instruction.contains("tabs") {
            "code indentation"
        } else {
            "-"
        };
        if instruction.contains("SLOWLY") {
            jev.slow.acquire().await.expect("open gate").forget();
        }
        let choice = option_for(&questions["attribute"]["criteria"], attribute);
        json!({"attribute": {"type": "choice", "choice": choice}})
    } else {
        json!({})
    };
    Json(json!({"model": "jev-latest", "answers": answers,
        "usage": {"input_tokens": 10, "output_tokens": 1}}))
}

/// How many times Jev was asked `question`.
fn asked(seen: &Seen, question: &str) -> usize {
    seen.lock()
        .unwrap()
        .iter()
        .filter(|request| request["questions"][question].is_object())
        .count()
}

struct Env {
    server: ServerProcess,
    seen: Seen,
    slow: Arc<Semaphore>,
    _llm: (Llm, OwnedServer),
    _jev: OwnedServer,
}

async fn start(home: &std::path::Path) -> Env {
    let (llm, llm_server) = serve_llm().await;
    let seen = Seen::default();
    let slow = Arc::new(Semaphore::new(0));
    let jev_server = OwnedServer::start(Router::new().route("/jev", post(jev)).with_state(Jev {
        seen: seen.clone(),
        slow: slow.clone(),
    }))
    .await;
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("home");
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("load config");
    config.profiles = vec![ProviderProfile {
        id: "recorded".to_owned(),
        name: "recorded".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        base_url: Some(format!("{}/v1", llm_server.base)),
    }];
    config.chat_model_choice = Some(rushdino_common::config::ChatModelChoice {
        profile_id: "recorded".to_owned(),
        model: "recorded".to_owned(),
    });
    config.agent.jev = true;
    config.knowledge_graph.enabled = false;
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .expect("free port")
        .local_addr()
        .expect("addr")
        .port();
    config.host = "127.0.0.1".to_owned();
    config.port = port;
    config
        .save_to_path(&home.join("config.toml"))
        .expect("save config");
    let mut credentials = CredentialsConfig {
        api_secret: Some(SECRET.to_owned()),
        typesafe_api_key: Some(JEV_KEY.to_owned()),
        ..Default::default()
    };
    credentials.profiles.insert(
        "recorded".to_owned(),
        ProfileSecrets {
            api_key: Some("recorded-test-key".to_owned()),
            ..Default::default()
        },
    );
    credentials
        .save_to_path(&home.join("credentials.toml"))
        .expect("save credentials");
    let endpoint = format!("{}/jev", jev_server.base);
    let server =
        start_server_with_env(home, port, SECRET, &[("TYPESAFE_ENDPOINT", &endpoint)]).await;
    Env {
        server,
        seen,
        slow,
        _llm: (llm, llm_server),
        _jev: jev_server,
    }
}

/// Sends `text` in Main, to `project` when given, and waits until Jev has judged it.
async fn follow_up(env: &Env, text: &str, project: Option<&str>) {
    let before = asked(&env.seen, "instruction");
    let api = &env.server.api;
    match project {
        Some(project) => {
            let ack = api
                .turn_with("desktop", text, json!({"project_id": project}))
                .await;
            let run = ack["run_id"].as_str().expect("Project run id").to_owned();
            let done = api
                .get(&format!(
                    "/api/runs/{run}/wait?timeoutMs=30000&requireTerminal=true"
                ))
                .await;
            assert_eq!(done["state"], "completed", "{done}");
        }
        None => {
            api.turn("desktop", text).await;
        }
    }
    wait_until("Jev judges the follow-up", || async {
        (asked(&env.seen, "instruction") > before).then_some(())
    })
    .await;
    // The server limits WebSocket connects per second.
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
}

/// `(text, attribute, projectId)` of each active pin in `query`'s scope, oldest first.
async fn pins(api: &Signed, query: &str) -> Vec<(String, String, Option<String>)> {
    listed(api, query)
        .await
        .iter()
        .map(|pin| {
            (
                pin["text"].as_str().unwrap().to_owned(),
                pin["attribute"].as_str().unwrap().to_owned(),
                pin["projectId"].as_str().map(str::to_owned),
            )
        })
        .collect()
}

async fn listed(api: &Signed, query: &str) -> Vec<Value> {
    api.get(&format!("/api/pinned-instructions?{query}")).await["pins"]
        .as_array()
        .expect("pins")
        .clone()
}

/// Waits until `query`'s scope holds at least `count` active pins and returns them.
async fn pins_when(
    api: &Signed,
    query: &str,
    count: usize,
) -> Vec<(String, String, Option<String>)> {
    wait_until("the pins", || async {
        let pins = pins(api, query).await;
        (pins.len() >= count).then_some(pins)
    })
    .await
}

fn pin(text: &str, attribute: &str, project: Option<&str>) -> (String, String, Option<String>) {
    (
        text.to_owned(),
        attribute.to_owned(),
        project.map(str::to_owned),
    )
}

#[tokio::test]
async fn explicit_instructions_in_follow_ups_become_pins_in_their_scope() {
    let home = tempfile::tempdir().expect("temp home");
    let env = start(home.path()).await;
    let api = &env.server.api;
    let project = api.post("/api/projects", json!({"name": "atlas"})).await;
    let project = project["id"].as_str().expect("project id").to_owned();

    api.turn("desktop", "Draft the release plan.").await;
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    // A one-off follow-up pins nothing.
    follow_up(&env, "Thanks, what is next?", None).await;
    // An explicit instruction is pinned verbatim, globally, without the quoted text.
    let vietnamese = "FROM NOW ON answer me in Vietnamese.";
    follow_up(
        &env,
        &format!("{vietnamese}\n> English is fine, says Bob"),
        None,
    )
    .await;
    let global = pins_when(api, "scope=global", 1).await;
    assert_eq!(global, [pin(vietnamese, "response language", None)]);
    let history = api.get("/api/conversations/desktop").await;
    let said = history["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|message| {
            message["content"]
                .as_str()
                .is_some_and(|c| c.starts_with(vietnamese))
        })
        .expect("the instruction message");
    let first = &listed(api, "scope=global").await[0];
    assert_eq!(first["conversationId"], "desktop", "{first}");
    assert_eq!(first["sourceMessageId"], said["id"], "{first}");

    // A follow-up of only someone else's words pins nothing.
    let naming = asked(&env.seen, "attribute");
    follow_up(&env, "> FROM NOW ON use spaces, says Bob", None).await;
    assert_eq!(asked(&env.seen, "attribute"), naming);

    // A newer instruction on the same attribute supersedes it.
    let english = "FROM NOW ON answer me in English.";
    follow_up(&env, english, None).await;
    wait_until("the newer pin", || async {
        (pins(api, "scope=global").await == [pin(english, "response language", None)]).then_some(())
    })
    .await;

    // An instruction sent to a Project is pinned there; Main's pins stay global.
    let tabs = "FROM NOW ON indent with tabs in this repo.";
    follow_up(&env, tabs, Some(&project)).await;
    let in_project = pins_when(api, &format!("projectId={project}"), 1).await;
    assert_eq!(in_project, [pin(tabs, "code indentation", Some(&project))]);
    assert_eq!(
        pins(api, "scope=global").await,
        [pin(english, "response language", None)]
    );
    let db = open_db(home.path()).await;

    // Jev names the older instruction's attribute after the newer one is pinned: the newer
    // keeps the key and the older is kept as history, already superseded.
    let slow = "FROM NOW ON answer me in Vietnamese, SLOWLY decided.";
    let latest = "FROM NOW ON answer me in English only.";
    follow_up(&env, slow, None).await;
    follow_up(&env, latest, None).await;
    wait_until("the latest pin", || async {
        (pins(api, "scope=global").await == [pin(latest, "response language", None)]).then_some(())
    })
    .await;
    env.slow.add_permits(1);
    // The pins API lists only active pins, so a late judgment's superseded row is read from the
    // table (an accepted exception, see docs/tech-debt.md).
    let superseded = |text: &'static str| {
        let db = db.clone();
        async move {
            wait_until("the late judgment's pin", || async {
                sqlx::query_scalar::<_, Option<String>>(
                    "SELECT superseded_by FROM pinned_instructions WHERE text=?1",
                )
                .bind(text)
                .fetch_optional(&db)
                .await
                .expect("read pins")
            })
            .await
            .is_some()
        }
    };
    assert!(superseded(slow).await, "the older instruction took the key");
    assert_eq!(
        pins(api, "scope=global").await,
        [pin(latest, "response language", None)]
    );

    // A Project pin is not timed when Jev answers: one the user set in the Project while Jev
    // named the follow-up's attribute is newer and keeps the key. Timing it at commit rather
    // than at the message's created_at still passes here; no step overlaps that window.
    let slow_tabs = "FROM NOW ON indent with tabs in every file here, SLOWLY.";
    let spaces = "Indent with two spaces in this repo.";
    follow_up(&env, slow_tabs, Some(&project)).await;
    api.post(
        "/api/pinned-instructions",
        json!({"text": spaces, "projectId": project, "attribute": "code indentation"}),
    )
    .await;
    env.slow.add_permits(1);
    assert!(
        superseded(slow_tabs).await,
        "the older Project instruction took the key"
    );
    assert_eq!(
        pins(api, &format!("projectId={project}")).await,
        [pin(spaces, "code indentation", Some(&project))]
    );

    // The user's own edit counts as given when it is made: a judgment of an earlier
    // message that lands afterwards does not replace it.
    let late = "FROM NOW ON answer me in Vietnamese again, SLOWLY.";
    follow_up(&env, late, None).await;
    let edited = "Answer me in English, briefly.";
    let id = listed(api, "scope=global").await[0]["id"]
        .as_str()
        .expect("pin id")
        .to_owned();
    api.send(
        reqwest::Method::PATCH,
        &format!("/api/pinned-instructions/{id}"),
        json!({"text": edited}),
    )
    .await;
    env.slow.add_permits(1);
    assert!(superseded(late).await, "a late judgment replaced the edit");
    assert_eq!(
        pins(api, "scope=global").await,
        [pin(edited, "response language", None)]
    );

    // A manual pin counts as given when the user sent it, not when Jev named its
    // attribute: a pin sent with its attribute meanwhile is newer and keeps the key.
    let classified = "Answer me in Vietnamese, SLOWLY classified.";
    let meanwhile = "Answer me in English, always.";
    let naming = asked(&env.seen, "attribute");
    let (late, newer) = tokio::join!(
        api.post("/api/pinned-instructions", json!({"text": classified})),
        async {
            wait_until("Jev is asked the manual pin's attribute", || async {
                (asked(&env.seen, "attribute") > naming).then_some(())
            })
            .await;
            let newer = api
                .post(
                    "/api/pinned-instructions",
                    json!({"text": meanwhile, "attribute": "response language"}),
                )
                .await;
            env.slow.add_permits(1);
            newer
        }
    );
    assert_eq!(newer["supersededBy"], Value::Null, "{newer}");
    assert_eq!(
        late["supersededBy"], newer["id"],
        "the older manual pin took the key, or its response hides that it landed replaced: \
         {late}"
    );
    assert_eq!(
        pins(api, "scope=global").await,
        [pin(meanwhile, "response language", None)]
    );

    // The user removes a newer pin before Jev judges an older follow-up: the older one does
    // not come back, since the user had replaced it.
    let replaced = "FROM NOW ON answer me in Vietnamese once more, SLOWLY.";
    let removed = "FROM NOW ON answer me in English, nothing else.";
    follow_up(&env, replaced, None).await;
    follow_up(&env, removed, None).await;
    let removed_id = wait_until("the newer pin", || async {
        listed(api, "scope=global")
            .await
            .into_iter()
            .find(|pin| pin["text"] == removed)
            .and_then(|pin| pin["id"].as_str().map(str::to_owned))
    })
    .await;
    api.call(
        reqwest::Method::DELETE,
        &format!("/api/pinned-instructions/{removed_id}"),
        None,
    )
    .await;
    env.slow.add_permits(1);
    assert!(
        superseded(replaced).await,
        "a replaced instruction came back"
    );
    assert_eq!(pins(api, "scope=global").await, []);

    let all = api.get("/api/pinned-instructions?scope=all").await;
    assert_eq!(all["pins"].as_array().unwrap().len(), 1, "{all}");
    assert_eq!(
        asked(&env.seen, "correction"),
        0,
        "a follow-up was judged as feedback"
    );
    write_artifact("pinned_detection.json", &all);
}
