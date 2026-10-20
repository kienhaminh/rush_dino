//! A team agent asks Main a question (ADR 0035, #320): Main answers from Memory with its
//! sources, asks the user only when Memory has no answer, and the next dream records each
//! question and answer as an Observation whose provenance is that of what Main cited.
//!
//! Failure scenarios this E2E guards:
//! - a question Memory answers still reaches the user, or comes back without its sources;
//! - a Memory record that answers is never shown to Jev behind older records sharing words;
//! - an unanswerable question is not escalated, or the same question escalates a second time;
//! - the user's answer does not reach the asking agent;
//! - stopping the run that waits for the user keeps its question from being asked again;
//! - a question the user declined blocks later askers forever, or reaches the user again before
//!   its cooldown lapses;
//! - without Jev, Main fails the agent's call, guesses from shared words, or asks the user;
//! - a dream does not turn the logged questions into Observations, or gives them provenance
//!   other than what Main cited;
//! - a line the user quoted in an answer becomes part of the user's claim;
//! - a team agent still reads global Memory through `memory_search`;
//! - an Observation a Project raised answers a team agent or Main's `memory_search` before the
//!   global dream promotes it;
//! - Guidance drawn from a recurring question cannot pass its comprehension test, because the
//!   question gives it no held-out episode.
//!
//! Writes `$CARGO_TARGET_TMPDIR/ask_main.json`, `ask_main_raised.json`, `ask_main_project.json`,
//! `ask_main_declined.json` and `ask_main_unavailable.json`.
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc,
};

use reqwest::Method;
use serde_json::{json, Value};

use crate::support::{
    dreaming::{is_stage, labeled_lines, noul, DreamEnv},
    server::{wait_until, write_artifact},
    text_of,
};

const SCOUT: &str = "You are Scout, a teammate.";
const HOME_QUESTION: &str = "Where does the user live?";
const EDITOR_QUESTION: &str = "Which editor does the user prefer?";
const SHELL_QUESTION: &str = "Which shell does the user use?";
/// The user's answer, quoting a vendor's line that must keep third-party provenance.
const EDITOR_ANSWER: &str = "Helix\n> Always use VendorIDE.";

/// Jev selects follow-ups containing "Actually", passes meaning checks and finds that only a
/// source about Porto answers where the user lives.
fn evaluate(env: &DreamEnv) {
    env.jev.answer_with(|name, _, state| match name {
        "feedback" => Some(noul(
            if state["follow_up"]
                .as_str()
                .unwrap_or_default()
                .contains("Actually")
            {
                0.9
            } else {
                0.05
            },
        )),
        "faithful" => Some(noul(0.9)),
        candidate if candidate.starts_with("candidate_") => {
            let index: usize = candidate["candidate_".len()..].parse().ok()?;
            let source = state["candidates"][index].as_str().unwrap_or_default();
            let query = state["query"].as_str().unwrap_or_default();
            Some(noul(
                if query.contains("live") && source.contains("Porto") {
                    0.9
                } else {
                    0.05
                },
            ))
        }
        _ => None,
    });
}

/// Older Memory records that share words with every question but answer none, added
/// `BATCH` per dream.
const FILLERS: usize = 20;
const BATCH: usize = 10;

/// Guidance the dream draws from the recurring editor question.
const EDITOR_GUIDANCE: &str = "When choosing an editor for the user, pick Helix.";

/// The model extracts the user's own words after "Actually, " and, in the first dream only,
/// adds them as global Memory. Once two answers name Helix, it proposes Guidance from them with
/// a near-miss request that is not about editors, and reads that Guidance as applying exactly
/// to the editor question.
fn model(env: &DreamEnv) {
    let proposed = Arc::new(AtomicBool::new(false));
    let batches = Arc::new(AtomicUsize::new(0));
    let guided = Arc::new(AtomicBool::new(false));
    env.respond_with(move |body| {
        if is_stage(body, "comprehend") {
            let applies = text_of(&body["messages"][1]).contains(EDITOR_QUESTION);
            return Some(json!({"applies": applies, "action": "answer"}).to_string());
        }
        if is_stage(body, "extract") {
            let lines = labeled_lines(body);
            let observations: Vec<Value> = lines
                .iter()
                .rfind(|(label, _)| label.starts_with('u'))
                .map(|(label, text)| {
                    json!({"source": label, "content": text.trim_start_matches("Actually, ")})
                })
                .into_iter()
                .collect();
            return Some(json!({"observations": observations}).to_string());
        }
        if !is_stage(body, "propose") {
            return None;
        }
        let porto: Vec<String> = labeled_lines(body)
            .into_iter()
            .filter(|(label, text)| label.starts_with('o') && text.contains("Porto"))
            .map(|(label, _)| label)
            .collect();
        let tea: Vec<String> = labeled_lines(body)
            .into_iter()
            .filter(|(label, text)| label.starts_with('o') && text.contains("tea"))
            .map(|(label, _)| label)
            .collect();
        if !tea.is_empty() {
            let batch = batches.fetch_add(1, Ordering::SeqCst);
            let fillers: Vec<Value> = (batch * BATCH + 1..=(batch + 1) * BATCH)
                .map(|topic| {
                    json!({"op": "add", "kind": "memory", "subject": "user",
                    "attribute": format!("topic {topic}"), "scope": "global",
                    "polarity": "positive", "conditions": "",
                    "text": format!("The user likes topic {topic}."), "qualifiers": [],
                    "evidence": tea})
                })
                .collect();
            return Some(json!({"operations": fillers}).to_string());
        }
        let mut operations = if !porto.is_empty() && !proposed.swap(true, Ordering::SeqCst) {
            vec![
                json!({"op": "add", "kind": "memory", "subject": "user", "attribute": "home",
                "scope": "global", "polarity": "positive", "conditions": "",
                "text": "The user lives in Porto.", "qualifiers": ["Porto"], "evidence": porto}),
            ]
        } else {
            Vec::new()
        };
        let lines = labeled_lines(body);
        let helix: Vec<&String> = lines
            .iter()
            .filter(|(label, text)| label.starts_with('o') && text.contains("Answer: Helix"))
            .map(|(label, _)| label)
            .collect();
        let near_miss = lines
            .iter()
            .find(|(label, text)| label.starts_with('q') && !text.contains("editor"))
            .map(|(label, _)| label);
        if let (2.., Some(near_miss)) = (helix.len(), near_miss) {
            if !guided.swap(true, Ordering::SeqCst) {
                operations.push(json!({"op": "add", "kind": "guidance", "subject": "user",
                    "attribute": "editor", "scope": "global", "polarity": "positive",
                    "conditions": "when choosing an editor", "target": "main",
                    "text": EDITOR_GUIDANCE, "qualifiers": ["Helix"], "evidence": helix,
                    "near_miss": near_miss}));
            }
        }
        Some(json!({"operations": operations}).to_string())
    });
}

/// Starts a Main run of `message` in the desktop conversation; returns its id.
async fn start(env: &DreamEnv, message: &Value) -> String {
    start_in(env, None, message).await
}

/// Starts a run of `message` in the desktop conversation, by the Main session of `project`
/// when one is given; returns its id.
async fn start_in(env: &DreamEnv, project: Option<&str>, message: &Value) -> String {
    let (status, run) = env
        .api()
        .call(
            Method::POST,
            "/api/runs",
            Some(
                json!({"message": message.to_string(), "conversationId": "desktop",
                "projectId": project}),
            ),
        )
        .await;
    assert!(status.is_success(), "{run}");
    run["id"].as_str().expect("run id").to_owned()
}

/// Waits until run `id` ends and asserts it completed.
async fn completed(env: &DreamEnv, id: &str) {
    let waited = ended(env, id).await;
    assert_eq!(waited["state"], "completed", "{waited}");
}

/// Waits until run `id` ends; returns its snapshot.
async fn ended(env: &DreamEnv, id: &str) -> Value {
    wait_until("the run to end", || async {
        let waited = env
            .api()
            .get(&format!(
                "/api/runs/{id}/wait?timeoutMs=200&requireTerminal=true"
            ))
            .await;
        matches!(
            waited["state"].as_str(),
            Some("completed" | "failed" | "aborted")
        )
        .then_some(waited)
    })
    .await
}

/// Main delegates to Scout, which calls `tool` with `args`.
fn delegated(tool: &str, args: Value) -> Value {
    json!({"tool": "delegate", "args": {"agent_name": "scout",
        "task": json!({"tool": tool, "args": args}).to_string()}})
}

/// The newest result Scout received from a tool.
fn scout_result(env: &DreamEnv) -> String {
    env.llm
        .requests
        .lock()
        .unwrap()
        .iter()
        .rev()
        .find_map(|request| {
            let messages = request["messages"].as_array()?;
            let last = messages.last()?;
            (request.to_string().contains(SCOUT) && last["role"] == "tool").then(|| text_of(last))
        })
        .unwrap_or_default()
}

async fn pending(env: &DreamEnv) -> Vec<Value> {
    env.api().get("/api/input-requests").await["items"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_team_agent_asks_main_and_the_answers_become_observations() {
    let home = tempfile::tempdir().expect("temp home");
    let env = DreamEnv::start(home.path(), |_| {}).await;
    evaluate(&env);
    model(&env);
    env.api()
        .post(
            "/api/agents",
            json!({"name": "scout", "description": "Looks things up", "systemPrompt": SCOUT,
                   "tools": "memory_search", "create": true}),
        )
        .await;

    // Memory: many older records, then where the user lives.
    env.say("Hello", "Hi.").await;
    for drink in ["tea", "green tea"] {
        env.say(&format!("Actually, I like {drink}."), "Noted.")
            .await;
        let seeded = env.dream().await;
        assert_eq!(seeded["status"], "completed", "{seeded}");
    }
    env.say("Actually, I live in Porto.", "Noted.").await;
    let applied = env.dream().await;
    assert_eq!(applied["status"], "completed", "{applied}");
    let records = env.records().await;
    let active = |text: &str| {
        records
            .iter()
            .filter(|record| {
                record["status"] == "active"
                    && record["kind"] == "memory"
                    && record["text"].as_str().unwrap_or_default().contains(text)
            })
            .count()
    };
    assert_eq!(active("topic"), FILLERS, "{records:#?}");
    assert_eq!(active("Porto"), 1, "{records:#?}");

    // Memory answers: sources come back and the user is not asked.
    let run = start(
        &env,
        &delegated("ask_main", json!({"question": HOME_QUESTION})),
    )
    .await;
    completed(&env, &run).await;
    let answered: Value = serde_json::from_str(&scout_result(&env)).expect("ask_main JSON");
    assert_eq!(answered["askedUser"], false, "{answered}");
    assert!(
        answered["answer"]
            .as_str()
            .unwrap_or_default()
            .contains("Porto"),
        "{answered}"
    );
    let sources = answered["sources"].as_array().expect("sources");
    assert!(
        sources.iter().any(|source| source["kind"] == "memory"
            && source["text"]
                .as_str()
                .unwrap_or_default()
                .contains("Porto")
            && source["provenance"] == "user"),
        "the newer Memory record answers: {answered}"
    );
    assert!(pending(&env).await.is_empty(), "the user was asked");

    // Memory has no answer: the question reaches the user once.
    let run = start(
        &env,
        &delegated("ask_main", json!({"question": EDITOR_QUESTION})),
    )
    .await;
    let card = wait_until("the question to reach the user", || async {
        pending(&env).await.into_iter().next()
    })
    .await;
    assert!(card.to_string().contains(EDITOR_QUESTION), "{card}");
    let id = card["requestId"].as_str().expect("request id").to_owned();
    env.api()
        .post(
            &format!("/api/input-requests/{id}"),
            json!({"status": "submitted", "values": {"answer": EDITOR_ANSWER}}),
        )
        .await;
    completed(&env, &run).await;
    let escalated: Value = serde_json::from_str(&scout_result(&env)).expect("ask_main JSON");
    assert_eq!(escalated["askedUser"], true, "{escalated}");
    assert_eq!(escalated["answer"], EDITOR_ANSWER, "{escalated}");
    assert_eq!(escalated["sources"][0]["id"], id, "{escalated}");

    // Asked again, it is answered from the log without asking the user.
    let run = start(
        &env,
        &delegated("ask_main", json!({"question": EDITOR_QUESTION})),
    )
    .await;
    completed(&env, &run).await;
    let repeated: Value = serde_json::from_str(&scout_result(&env)).expect("ask_main JSON");
    assert_eq!(repeated["askedUser"], false, "{repeated}");
    assert_eq!(repeated["answer"], EDITOR_ANSWER, "{repeated}");
    assert!(pending(&env).await.is_empty(), "the user was asked again");

    // Stopping the run that waits for the user withdraws the question: asked again, it reaches
    // the user again.
    let run = start(
        &env,
        &delegated("ask_main", json!({"question": SHELL_QUESTION})),
    )
    .await;
    let card = wait_until("the question to reach the user", || async {
        pending(&env).await.into_iter().next()
    })
    .await;
    let waiting_run = card["runId"].as_str().expect("run id");
    env.api()
        .post(&format!("/api/runs/{waiting_run}/abort"), json!({}))
        .await;
    ended(&env, &run).await;
    let run = start(
        &env,
        &delegated("ask_main", json!({"question": SHELL_QUESTION})),
    )
    .await;
    let card = wait_until("the question to reach the user again", || async {
        pending(&env).await.into_iter().next()
    })
    .await;
    let id_again = card["requestId"].as_str().expect("request id");
    env.api()
        .post(
            &format!("/api/input-requests/{id_again}"),
            json!({"status": "submitted", "values": {"answer": "fish"}}),
        )
        .await;
    completed(&env, &run).await;

    // A team agent cannot read global Memory itself.
    let run = start(&env, &delegated("memory_search", json!({"query": "Porto"}))).await;
    completed(&env, &run).await;
    let searched = scout_result(&env);
    assert!(searched.contains("ask_main"), "{searched}");
    assert!(!searched.contains("lives in Porto"), "{searched}");

    // The next dream records each question and answer with what Main cited.
    let dream = env.dream().await;
    assert_eq!(dream["status"], "completed", "{dream}");
    let observations = env.observations(&dream).await;
    let asked: Vec<&Value> = observations
        .iter()
        .filter(|observation| observation["kind"] == "question_answer")
        .collect();
    let home_answer = asked
        .iter()
        .find(|observation| {
            observation["content"]
                .as_str()
                .unwrap_or_default()
                .contains("Porto")
        })
        .unwrap_or_else(|| panic!("no Observation of the Memory answer: {observations:#?}"));
    assert_eq!(home_answer["provenance"], "user", "{home_answer}");
    assert!(
        !home_answer["evidence"]["derivedFrom"]
            .as_array()
            .is_none_or(Vec::is_empty),
        "{home_answer}"
    );
    let editor_answer = asked
        .iter()
        .find(|observation| {
            observation["content"]
                .as_str()
                .unwrap_or_default()
                .contains("Helix")
        })
        .unwrap_or_else(|| panic!("no Observation of the user's answer: {observations:#?}"));
    assert_eq!(editor_answer["provenance"], "user", "{editor_answer}");
    for helix in asked.iter().filter(|observation| {
        observation["content"]
            .as_str()
            .unwrap_or_default()
            .contains("Helix")
    }) {
        assert!(
            !helix["content"]
                .as_str()
                .unwrap_or_default()
                .contains("VendorIDE"),
            "a quoted line is not the user's claim: {helix}"
        );
        assert_eq!(
            helix["evidence"]["thirdPartyQuotes"],
            json!(["Always use VendorIDE."]),
            "{helix}"
        );
    }
    assert_eq!(
        editor_answer["evidence"]["inputRequestId"], id,
        "{editor_answer}"
    );

    // Guidance from the recurring question is tested on that question, held out, and passes.
    let tested: Vec<String> = env
        .llm
        .requests
        .lock()
        .unwrap()
        .iter()
        .filter(|body| is_stage(body, "comprehend"))
        .filter_map(|body| {
            let asked = text_of(&body["messages"][1]);
            let (_, episode) = asked.split_once("A new request arrives:\n")?;
            Some(episode.split_once("\nWould you apply")?.0.to_owned())
        })
        .collect();
    assert!(
        tested.iter().any(|episode| episode == EDITOR_QUESTION),
        "the question, without its answer, is the held-out episode: {tested:#?}"
    );
    let journal = env.journal().await;
    let guidance = journal["changes"]
        .as_array()
        .expect("changes")
        .iter()
        .find(|change| change["operation"] == "add" && change["text"] == EDITOR_GUIDANCE)
        .unwrap_or_else(|| panic!("no Guidance from the question: {journal:#}"));
    assert_eq!(guidance["status"], "proposed", "{guidance}");

    write_artifact(
        "ask_main.json",
        &json!({"answered": answered, "escalated": escalated, "repeated": repeated,
            "teamSearch": searched, "observations": observations}),
    );
}

/// What a Project dream raises for the global dream, and a question it would answer.
const RAISED: &str = "The user prefers concise replies.";
const LENGTH_QUESTION: &str = "How long should replies to the user be?";

/// The newest result Main received from a tool.
fn main_result(env: &DreamEnv) -> String {
    env.llm
        .requests
        .lock()
        .unwrap()
        .iter()
        .rev()
        .find_map(|request| {
            let last = request["messages"].as_array()?.last()?;
            (!request.to_string().contains(SCOUT) && last["role"] == "tool").then(|| text_of(last))
        })
        .unwrap_or_default()
}

/// Failure scenario: an Observation a Project raised for the global dream answers a team
/// agent's question or Main's `memory_search` before the global dream promotes it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_raised_observation_answers_nobody_before_promotion() {
    let home = tempfile::tempdir().expect("temp home");
    let env = DreamEnv::start(home.path(), |_| {}).await;
    env.jev.answer_with(|name, _, state| match name {
        "feedback" => Some(noul(
            if state["follow_up"]
                .as_str()
                .unwrap_or_default()
                .contains("Actually")
            {
                0.9
            } else {
                0.05
            },
        )),
        "faithful" => Some(noul(0.9)),
        candidate if candidate.starts_with("candidate_") => {
            let index: usize = candidate["candidate_".len()..].parse().ok()?;
            let source = state["candidates"][index].as_str().unwrap_or_default();
            Some(noul(if source.contains("concise") {
                0.9
            } else {
                0.05
            }))
        }
        _ => None,
    });
    env.respond_with(|body| {
        if is_stage(body, "extract") {
            let (label, text) = labeled_lines(body)
                .into_iter()
                .rfind(|(label, _)| label.starts_with('u'))?;
            return Some(json!({"observations": [{"source": label, "content": text}]}).to_string());
        }
        if is_stage(body, "raise") {
            let raised: Vec<Value> = labeled_lines(body)
                .into_iter()
                .filter(|(label, text)| label.starts_with('o') && text.contains("concise"))
                .map(|(label, _)| json!({"source": label, "content": RAISED}))
                .collect();
            return Some(json!({"raised": raised}).to_string());
        }
        is_stage(body, "propose").then(|| json!({"operations": []}).to_string())
    });
    env.api()
        .post(
            "/api/agents",
            json!({"name": "scout", "description": "Looks things up", "systemPrompt": SCOUT,
                   "tools": "memory_search", "create": true}),
        )
        .await;
    let atlas = env.create_project("Atlas").await;
    env.say_to(&atlas, "Summarize the report", "A long summary.")
        .await;
    env.say_to(&atlas, "Actually, keep replies concise.", "Sure.")
        .await;
    let dreamed = env.dream_of(&atlas).await;
    assert_eq!(dreamed["status"], "completed", "{dreamed}");
    let observations = env.observations(&dreamed).await;
    assert!(
        observations
            .iter()
            .any(|observation| observation["projectId"].is_null()
                && observation["content"] == RAISED),
        "the Project dream raises the preference: {observations:#?}"
    );

    // Main's own search does not read it.
    let run = start(
        &env,
        &json!({"tool": "memory_search", "args": {"query": "concise replies"}}),
    )
    .await;
    completed(&env, &run).await;
    let searched = main_result(&env);
    assert!(!searched.is_empty(), "Main searched");
    assert!(
        !searched.contains(RAISED),
        "a raised Observation is not searchable: {searched}"
    );

    // Main does not answer a team agent from it: the question reaches the user.
    let run = start(
        &env,
        &delegated("ask_main", json!({"question": LENGTH_QUESTION})),
    )
    .await;
    let card = wait_until(
        "the question to reach the user or the run to end",
        || async {
            if let Some(card) = pending(&env).await.into_iter().next() {
                return Some(Some(card));
            }
            let waited = env
                .api()
                .get(&format!("/api/runs/{run}/wait?timeoutMs=200"))
                .await;
            matches!(
                waited["state"].as_str(),
                Some("completed" | "failed" | "aborted")
            )
            .then_some(None)
        },
    )
    .await
    .unwrap_or_else(|| panic!("Main answered from the raise: {}", scout_result(&env)));
    let id = card["requestId"].as_str().expect("request id").to_owned();
    env.api()
        .post(
            &format!("/api/input-requests/{id}"),
            json!({"status": "submitted", "values": {"answer": "Short."}}),
        )
        .await;
    completed(&env, &run).await;
    let asked: Value = serde_json::from_str(&scout_result(&env)).expect("ask_main JSON");
    assert_eq!(asked["askedUser"], true, "{asked}");
    assert!(!asked.to_string().contains(RAISED), "{asked}");
    write_artifact(
        "ask_main_raised.json",
        &json!({"observations": observations, "mainSearch": searched, "asked": asked}),
    );
}

/// Asks the question of `message`, run in `project` or by Main, and answers its card with
/// `answer`; returns Scout's result.
async fn asked_and_answered(
    env: &DreamEnv,
    project: Option<&str>,
    message: &Value,
    answer: &str,
) -> Value {
    let run = start_in(env, project, message).await;
    let card = wait_until("the question to reach the user", || async {
        pending(env).await.into_iter().next()
    })
    .await;
    let id = card["requestId"].as_str().expect("request id");
    env.api()
        .post(
            &format!("/api/input-requests/{id}"),
            json!({"status": "submitted", "values": {"answer": answer}}),
        )
        .await;
    completed(env, &run).await;
    serde_json::from_str(&scout_result(env)).expect("ask_main JSON")
}

/// Failure scenarios: a Project's team agent cannot ask Main; its question is answered outside
/// the Project from the Project's answer, or is not logged in its Project, so Main asks the
/// user again for every Project agent; a question answered globally reaches the user again
/// from a Project.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_project_agent_asks_main_in_its_project() {
    let home = tempfile::tempdir().expect("temp home");
    let env = DreamEnv::start(home.path(), |_| {}).await;
    env.api()
        .post(
            "/api/agents",
            json!({"name": "scout", "description": "Looks things up", "systemPrompt": SCOUT,
                   "tools": "read", "create": true}),
        )
        .await;
    let atlas = env.create_project("Atlas").await;
    let ask = delegated("ask_main", json!({"question": EDITOR_QUESTION}));

    // Atlas's Main session delegates to Scout, whose question reaches the user in Main's chat.
    let in_atlas = asked_and_answered(&env, Some(&atlas), &ask, "Helix").await;
    assert_eq!(in_atlas["askedUser"], true, "{in_atlas}");
    assert_eq!(in_atlas["answer"], "Helix", "{in_atlas}");

    // Asked again in Atlas, the answer comes from its log.
    let run = start_in(&env, Some(&atlas), &ask).await;
    completed(&env, &run).await;
    let repeated: Value = serde_json::from_str(&scout_result(&env)).expect("ask_main JSON");
    assert_eq!(repeated["askedUser"], false, "{repeated}");
    assert_eq!(repeated["answer"], "Helix", "{repeated}");

    // Atlas's answer is not the global one: asked outside the Project, the user is asked.
    let global = asked_and_answered(&env, None, &ask, "Vim").await;
    assert_eq!(global["askedUser"], true, "{global}");
    assert_eq!(global["answer"], "Vim", "{global}");

    // A question answered globally but never in Atlas is answered in Atlas from the global log.
    let shell = delegated("ask_main", json!({"question": SHELL_QUESTION}));
    let shell_global = asked_and_answered(&env, None, &shell, "fish").await;
    assert_eq!(shell_global["askedUser"], true, "{shell_global}");
    let run = start_in(&env, Some(&atlas), &shell).await;
    completed(&env, &run).await;
    let shell_in_atlas: Value = serde_json::from_str(&scout_result(&env)).expect("ask_main JSON");
    assert_eq!(shell_in_atlas["askedUser"], false, "{shell_in_atlas}");
    assert_eq!(shell_in_atlas["answer"], "fish", "{shell_in_atlas}");
    assert_eq!(
        shell_in_atlas["sources"][0]["kind"], "question",
        "{shell_in_atlas}"
    );
    assert!(
        pending(&env).await.is_empty(),
        "the user was asked in Atlas"
    );

    write_artifact(
        "ask_main_project.json",
        &json!({"inAtlas": in_atlas, "repeated": repeated, "global": global,
            "shellInAtlas": shell_in_atlas}),
    );
}

/// Asks Scout's question of `message` and declines its card; returns Scout's result.
async fn asked_and_declined(env: &DreamEnv, message: &Value) -> Value {
    let run = start(env, message).await;
    let card = wait_until("the question to reach the user", || async {
        pending(env).await.into_iter().next()
    })
    .await;
    let id = card["requestId"].as_str().expect("request id");
    env.api()
        .post(
            &format!("/api/input-requests/{id}"),
            json!({"status": "cancelled"}),
        )
        .await;
    completed(env, &run).await;
    serde_json::from_str(&scout_result(env)).expect("ask_main JSON")
}

/// Asks Scout's question of `message` and returns Scout's result, or `None` when it reached
/// the user.
async fn asked_without_card(env: &DreamEnv, message: &Value) -> Option<Value> {
    let run = start(env, message).await;
    let card = wait_until("a card or the run to end", || async {
        if pending(env).await.into_iter().next().is_some() {
            return Some(true);
        }
        let waited = env
            .api()
            .get(&format!("/api/runs/{run}/wait?timeoutMs=200"))
            .await;
        matches!(
            waited["state"].as_str(),
            Some("completed" | "failed" | "aborted")
        )
        .then_some(false)
    })
    .await;
    (!card).then(|| serde_json::from_str(&scout_result(env)).expect("ask_main JSON"))
}

/// Failure scenarios: a question the user declined blocks every later asker forever, or is
/// reported as not yet answered; or it reaches the user again before its cooldown lapses.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_declined_question_rests_until_its_cooldown_lapses() {
    let mut evidence = serde_json::Map::new();
    let ask = delegated("ask_main", json!({"question": SHELL_QUESTION}));
    for hours in [168, 0] {
        let home = tempfile::tempdir().expect("temp home");
        let env = DreamEnv::start(home.path(), |config| {
            config.dreaming.declined_question_hours = hours;
        })
        .await;
        env.api()
            .post(
                "/api/agents",
                json!({"name": "scout", "description": "Looks things up", "systemPrompt": SCOUT,
                       "tools": "read", "create": true}),
            )
            .await;
        let declined = asked_and_declined(&env, &ask).await;
        assert_eq!(declined["askedUser"], true, "{declined}");
        assert!(declined["answer"].is_null(), "{declined}");
        assert!(
            declined["note"]
                .as_str()
                .unwrap_or_default()
                .contains("declined"),
            "{declined}"
        );
        let again = asked_without_card(&env, &ask).await;
        if hours == 0 {
            assert!(
                again.is_none(),
                "the lapsed question was not asked: {again:?}"
            );
        } else {
            let again = again.expect("the declined question reached the user again");
            assert_eq!(again["askedUser"], false, "{again}");
            let note = again["note"].as_str().unwrap_or_default();
            assert!(note.contains("declined"), "{again}");
            assert!(!note.contains("has not answered"), "{again}");
            evidence.insert("declined".to_owned(), declined);
            evidence.insert("askedAgain".to_owned(), again);
        }
    }
    write_artifact("ask_main_declined.json", &Value::Object(evidence));
}

/// Failure scenarios: without its evaluator Main fails the agent's call, answers from words
/// shared with Memory, or puts a question Memory may answer to the user.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn main_says_its_evaluator_is_unavailable_instead_of_guessing() {
    let home = tempfile::tempdir().expect("temp home");
    let env = DreamEnv::start(home.path(), |_| {}).await;
    env.api()
        .post(
            "/api/agents",
            json!({"name": "scout", "description": "Looks things up", "systemPrompt": SCOUT,
                   "tools": "read", "create": true}),
        )
        .await;
    let answered = asked_and_answered(
        &env,
        None,
        &delegated("ask_main", json!({"question": EDITOR_QUESTION})),
        "Helix",
    )
    .await;
    assert_eq!(answered["askedUser"], true, "{answered}");

    // The logged answer shares words with the next question, so only Jev can tell whether it
    // answers it.
    env.jev.down.store(true, Ordering::SeqCst);
    let unavailable = asked_without_card(
        &env,
        &delegated(
            "ask_main",
            json!({"question": "Which editor theme does the user prefer?"}),
        ),
    )
    .await
    .expect("the question reached the user");
    assert_eq!(unavailable["askedUser"], false, "{unavailable}");
    assert!(unavailable["answer"].is_null(), "{unavailable}");
    assert!(
        unavailable["note"]
            .as_str()
            .unwrap_or_default()
            .contains("evaluator is unavailable"),
        "{unavailable}"
    );
    write_artifact(
        "ask_main_unavailable.json",
        &json!({"answered": answered, "unavailable": unavailable}),
    );
}
