//! A single dream routes each bot's personal experience and feedback through that bot's model.
use serde_json::{json, Value};

use crate::support::{
    dreaming::{
        is_stage, labeled_lines, noul, request_text, DreamEnv, EDITOR_MODEL, MAIN_MODEL,
        WRITER_MODEL,
    },
    server::{open_db, wait_until},
};

#[tokio::test]
async fn direct_subscription_uses_its_advertised_model_and_defers_an_empty_account() {
    use crate::support::tool_llm::serve_llm_with_models;
    use rushdino_common::config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile};

    let home = tempfile::tempdir().unwrap();
    let (ready, ready_server) = serve_llm_with_models(&["gpt-6.2-astra"]).await;
    let (empty, empty_server) = serve_llm_with_models(&[]).await;
    let env = DreamEnv::start_with(
        home.path(),
        |config| {
            for (id, url) in [("paid", &ready_server.base), ("empty", &empty_server.base)] {
                config.profiles.push(ProviderProfile {
                    id: id.into(),
                    name: id.into(),
                    auth_method: AuthMethod::OAuth,
                    provider_kind: Provider::OpenAI,
                    base_url: Some(format!("{url}/v1")),
                });
            }
        },
        |credentials| {
            for id in ["paid", "empty"] {
                credentials.profiles.insert(
                    id.into(),
                    ProfileSecrets {
                        access_token: Some(format!("{id}-fixture")),
                        ..Default::default()
                    },
                );
            }
        },
    )
    .await;
    for (bot, account) in [("writer", "paid"), ("editor", "empty")] {
        env.api().post("/api/agents", json!({
            "name":bot, "systemPrompt":"Review drafts.", "description":"Reviews drafts",
            "create":true,"inboxEnabled":true,"greet":false,"profileId":"recorded","model":WRITER_MODEL
        })).await;
        peer_say(&env, home.path(), bot, &format!("{bot} reviews a draft.")).await;
        let (status, response) = env
            .api()
            .call(
                reqwest::Method::PATCH,
                &format!("/api/agents/{bot}"),
                Some(json!({"profileId":account,"model":"model-no-longer-offered"})),
            )
            .await;
        assert!(status.is_success(), "{response}");
    }
    let run = env.dream().await;
    assert_eq!(run["status"], "completed", "{run}");
    let requests = ready.requests.lock().unwrap();
    assert!(requests
        .iter()
        .any(|r| is_stage(r, "experience") && request_text(r).contains("writer reviews a draft.")));
    assert!(requests
        .iter()
        .all(|r| r["model"] == "gpt-6.2-astra"
            && !request_text(r).contains("editor reviews a draft.")));
    assert!(empty.requests.lock().unwrap().is_empty());
    assert!(!env
        .llm
        .requests
        .lock()
        .unwrap()
        .iter()
        .any(|r| is_stage(r, "experience") && request_text(r).contains("editor reviews a draft.")));
}

#[cfg(unix)]
#[tokio::test]
async fn dream_replaces_a_removed_model_with_the_same_subscriptions_advertised_default() {
    use std::os::unix::fs::PermissionsExt;

    let home = tempfile::tempdir().unwrap();
    let codex = home.path().join("codex");
    std::fs::write(&codex, r#"#!/bin/sh
case "$1" in
  --version) echo "codex-test";;
  login) echo "Logged in using ChatGPT";;
  app-server)
    while IFS= read -r line; do
      case "$line" in
        *'"initialize"'*) echo '{"id":1,"result":{}}';;
        *'"model/list"'*) echo '{"id":2,"result":{"data":[{"id":"gpt-6.2-sol"},{"id":"gpt-6.2-astra","isDefault":true}]}}'; exit 0;;
      esac
    done;;
  exec)
    # Record only the model argument. The fixture never stores the prompt.
    echo "$4" >> "$HOME/dream-calls"
    cat >/dev/null
    echo '{"type":"item.completed","item":{"type":"agent_message","text":"{\"lesson\":null}"}}'
    echo '{"type":"turn.completed","usage":{"input_tokens":1,"output_tokens":1}}';;
  *) exit 1;;
esac
"#).unwrap();
    std::fs::set_permissions(&codex, std::fs::Permissions::from_mode(0o755)).unwrap();
    let env = DreamEnv::start(home.path(), |config| {
        config.local_clis.home = Some(home.path().to_owned());
        config.local_clis.bin_dirs = vec![home.path().to_owned()];
        config.local_clis.discover_system_paths = false;
    })
    .await;
    env.api().post("/api/agents", json!({
        "name":"writer","description":"Reviews drafts","systemPrompt":"Review drafts.",
        "inboxEnabled":true,"greet":false,"create":true,"profileId":"recorded","model":WRITER_MODEL
    })).await;
    peer_say(&env, home.path(), "writer", "Review the first draft.").await;
    let (status, response) = env
        .api()
        .call(
            reqwest::Method::PATCH,
            "/api/agents/writer",
            Some(json!({"profileId":"cli:codex","model":"removed-model"})),
        )
        .await;
    assert!(status.is_success(), "{response}");
    let run = env.dream().await;
    assert_eq!(run["status"], "completed", "{run}");
    let calls = std::fs::read_to_string(home.path().join("dream-calls")).unwrap();
    assert!(!calls.is_empty());
    assert!(
        calls.lines().all(|model| model == "gpt-6.2-astra"),
        "{calls}"
    );
    assert!(!env
        .llm
        .requests
        .lock()
        .unwrap()
        .iter()
        .any(|r| is_stage(r, "experience") && request_text(r).contains("Review the first draft.")));
}

async fn peer_say(env: &DreamEnv, home: &std::path::Path, bot: &str, message: &str) {
    let pool = open_db(home).await;
    let bot_id: String = sqlx::query_scalar("SELECT id FROM bots WHERE slug=?1")
        .bind(bot)
        .fetch_one(&pool)
        .await
        .unwrap();
    let conversation = format!("desktop-peer:{bot_id}");
    let before: i64 = sqlx::query_scalar(
        "SELECT COALESCE(MAX(rowid),0) FROM messages WHERE conversation_id=?1 AND role='assistant'",
    )
    .bind(&conversation)
    .fetch_one(&pool)
    .await
    .unwrap();
    env.api()
        .post(
            &format!("/api/agents/{bot_id}/assign"),
            json!({"message":message}),
        )
        .await;
    wait_until("peer assignment reply", || async {
        sqlx::query_scalar::<_, i64>("SELECT rowid FROM messages WHERE conversation_id=?1 AND role='assistant' AND rowid>?2 LIMIT 1")
            .bind(&conversation).bind(before).fetch_optional(&pool).await.unwrap()
    }).await;
}

#[tokio::test]
async fn one_dream_routes_each_bots_exchanges_to_its_own_model() {
    let home = tempfile::tempdir().unwrap();
    let env = DreamEnv::start(home.path(), |_| {}).await;
    for (bot, model) in [
        ("main", MAIN_MODEL),
        ("writer", WRITER_MODEL),
        ("editor", EDITOR_MODEL),
    ] {
        env.api()
            .post(
                "/api/agents",
                json!({
                    "name":bot, "description":"Review drafts", "systemPrompt":"Review drafts.",
                    "inboxEnabled":true, "greet":false, "create":bot != "main",
                    "profileId":"recorded", "model":model
                }),
            )
            .await;
    }
    env.jev.answer_with(|name, _, _| match name {
        "feedback" | "faithful" => Some(noul(0.99)),
        _ => None,
    });
    env.respond_with(|body| {
        if is_stage(body, "experience_review") {
            return Some(json!({"approved":true}).to_string());
        }
        if is_stage(body, "experience") {
            return Some(
                json!({"lesson":"Check assumptions before choosing an approach."}).to_string(),
            );
        }
        if is_stage(body, "extract") {
            let (label, text) = labeled_lines(body)
                .into_iter()
                .rfind(|(label, _)| label.starts_with('u'))?;
            return Some(
                json!({"observations":[{"source":label,"kind":"correction","content":text}]})
                    .to_string(),
            );
        }
        is_stage(body, "propose").then(|| json!({"operations":[]}).to_string())
    });

    env.say("main-source: summarize", "A summary.").await;
    env.say("main-source: actually include dates", "Understood.")
        .await;
    for bot in ["writer", "editor"] {
        peer_say(&env, home.path(), bot, &format!("{bot}-source: summarize")).await;
        peer_say(
            &env,
            home.path(),
            bot,
            &format!("{bot}-source: actually include dates"),
        )
        .await;
    }
    let run = env.dream().await;
    assert_eq!(run["status"], "completed", "{run}");
    let requests = env.llm.requests.lock().unwrap().clone();
    for (bot, model) in [
        ("main", MAIN_MODEL),
        ("writer", WRITER_MODEL),
        ("editor", EDITOR_MODEL),
    ] {
        let marker = format!("{bot}-source:");
        for stage in ["experience", "experience_review", "extract"] {
            let matching: Vec<&Value> = requests
                .iter()
                .filter(|request| {
                    is_stage(request, stage) && request_text(request).contains(&marker)
                })
                .collect();
            assert!(
                !matching.is_empty(),
                "missing {stage} for {bot}: {requests:#?}"
            );
            assert!(
                matching.iter().all(|request| request["model"] == model),
                "wrong {stage} model for {bot}: {matching:#?}"
            );
            for other in ["main", "writer", "editor"]
                .into_iter()
                .filter(|other| *other != bot)
            {
                assert!(matching.iter().all(|request| !request_text(request).contains(&format!("{other}-source:"))), "{bot} {stage} contained {other}'s exchange: {matching:#?}");
            }
        }
    }
    let pool = open_db(home.path()).await;
    let trace_id = run["traceId"].as_str().expect("dream trace id");
    let models = wait_until("dream model trace spans", || async {
        let models: Vec<String> = sqlx::query_scalar(
            "SELECT DISTINCT model FROM trace_spans WHERE trace_id=?1 AND model IS NOT NULL",
        )
        .bind(trace_id)
        .fetch_all(&pool)
        .await
        .unwrap();
        [MAIN_MODEL, WRITER_MODEL, EDITOR_MODEL]
            .iter()
            .all(|expected| models.iter().any(|model| model == expected))
            .then_some(models)
    })
    .await;
    assert!(models.iter().any(|model| model == MAIN_MODEL));
    let bots: Vec<String> = sqlx::query_scalar(
        "SELECT b.slug FROM bot_personal_lessons l JOIN bots b ON b.id=l.bot_id WHERE l.lesson=?1 ORDER BY b.slug",
    )
    .bind("Check assumptions before choosing an approach.")
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(bots, ["editor", "main", "writer"]);
}

#[tokio::test]
async fn unavailable_peer_does_not_block_another_peers_experience() {
    let home = tempfile::tempdir().unwrap();
    let env = DreamEnv::start(home.path(), |_| {}).await;
    env.respond_with(|body| {
        if is_stage(body, "experience_review") {
            return Some(json!({"approved":true}).to_string());
        }
        if is_stage(body, "experience") {
            return Some(
                json!({"lesson":"Check assumptions before choosing an approach."}).to_string(),
            );
        }
        is_stage(body, "propose").then(|| json!({"operations":[]}).to_string())
    });
    for (bot, model) in [("writer", WRITER_MODEL), ("editor", EDITOR_MODEL)] {
        env.api()
            .post(
                "/api/agents",
                json!({
                    "name":bot, "description":"Review drafts", "systemPrompt":"Review drafts.",
                    "inboxEnabled":true, "greet":false, "create":true,
                    "profileId":"recorded", "model":model
                }),
            )
            .await;
        peer_say(
            &env,
            home.path(),
            bot,
            &format!("{bot}-availability-source"),
        )
        .await;
    }
    // A new OAuth profile is not signed in. The operator changes only writer's route
    // after its exchange, so a fallback to the default model would leak that exchange.
    let disconnected = env
        .api()
        .post(
            "/api/profiles",
            json!({
                "name":"Disconnected", "provider_kind":"openai", "auth_method":"oauth"
            }),
        )
        .await;
    let profile = disconnected["id"].as_str().expect("profile id");
    let (status, response) = env
        .api()
        .call(
            reqwest::Method::PATCH,
            "/api/agents/writer",
            Some(json!({
                "profileId":profile, "model":"gpt-6.2-sol"
            })),
        )
        .await;
    assert!(status.is_success(), "{response}");
    let _run = env.dream().await;
    let requests = env.llm.requests.lock().unwrap().clone();
    assert!(
        !requests
            .iter()
            .any(|request| is_stage(request, "experience")
                && request_text(request).contains("writer-availability-source")),
        "unavailable writer fell back to another model: {requests:#?}"
    );
    assert!(
        requests
            .iter()
            .any(|request| is_stage(request, "experience_review")
                && request["model"] == EDITOR_MODEL
                && request_text(request).contains("editor-availability-source")),
        "healthy editor did not finish: {requests:#?}"
    );
    let pool = open_db(home.path()).await;
    let bots: Vec<String> = sqlx::query_scalar(
        "SELECT b.slug FROM bot_personal_lessons l JOIN bots b ON b.id=l.bot_id ORDER BY b.slug",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(bots, ["editor"]);
}
