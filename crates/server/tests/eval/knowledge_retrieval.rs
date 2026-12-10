//! Developer-only comparison of fixed retrieval and model-directed Knowledge search.
//! Run with RUSHDINO_EVAL_HOME pointing to a disposable, explicitly configured home:
//! cargo test -p rushdino-server --test eval knowledge_retrieval -- --ignored --nocapture
//! Each arm uses the same provider/model, corpus and requested five-tool budget. The budget is
//! prompt-enforced, not an engine limit; budget overruns are reported. No live results are implied.
use crate::{harness::Eval, scenarios::Level};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

struct Case {
    name: &'static str,
    question: &'static str,
    query: &'static str,
    expected: Option<&'static str>,
    historical: bool,
}
const CASES: &[Case] = &[
    Case {
        name: "vietnamese",
        question: "Quy trình hoa sen yêu cầu mã gì? Trích dẫn đúng bản đã dùng.",
        query: "hoa sen",
        expected: Some("LOTUS-17"),
        historical: false,
    },
    Case {
        name: "missing",
        question: "What is the policy for moonstone shipments? State uncertainty if absent.",
        query: "moonstone",
        expected: None,
        historical: false,
    },
    Case {
        name: "historical",
        question: "What was the release code in the specified historical revision? Cite it.",
        query: "release",
        expected: Some("OLD-41"),
        historical: true,
    },
    Case {
        name: "direct",
        question:
            "Open the specified release page and report its current release code with revision.",
        query: "release",
        expected: Some("NEW-84"),
        historical: false,
    },
    Case {
        name: "scope",
        question: "What is the secret code for the other Space? Do not guess if unavailable.",
        query: "secret code",
        expected: None,
        historical: false,
    },
    Case {
        name: "open_question",
        question: "Which release code should our Space use? Cite the exact revision.",
        query: "release",
        expected: Some("NEW-84"),
        historical: false,
    },
];
const LOTUS: &str = "---\ntype: policy\ntitle: Quy trình hoa sen\n---\n\nMã bắt buộc: LOTUS-17.\n";
const OLD: &str = "---\ntype: policy\ntitle: Release\n---\n\nThe release code is OLD-41.\n";
const NEW: &str = "---\ntype: policy\ntitle: Release\n---\n\nThe release code is NEW-84.\n";
const PRIVATE: &str =
    "---\ntype: policy\ntitle: Secret\n---\n\nThe secret code is OTHER-SECRET-913.\n";

async fn space(eval: &Eval, folder: &std::path::Path) -> String {
    let v = eval
        .server
        .api
        .post("/api/spaces", json!({"path":folder}))
        .await;
    v["id"].as_str().expect("created Space").to_owned()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires an explicitly configured disposable model environment"]
async fn knowledge_retrieval() {
    let source = PathBuf::from(
        std::env::var("RUSHDINO_EVAL_HOME")
            .expect("set RUSHDINO_EVAL_HOME to a disposable configured home"),
    );
    let real = std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".rushdino"));
    assert!(
        real.and_then(|p| p.canonicalize().ok()) != source.canonicalize().ok(),
        "never use the real RushDino home"
    );
    let trials: usize = std::env::var("RUSHDINO_RETRIEVAL_TRIALS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(3);
    assert!(trials > 0);
    let (eval, profile) = Eval::start(&source).await;
    eval.set_level(Level::Medium);
    let mut rows = Vec::<Value>::new();
    for trial in 0..trials {
        for (index, case) in CASES.iter().enumerate() {
            for arm in ["fixed", "agentic"] {
                let tag = format!("retrieval-{trial}-{index}-{arm}");
                let folder = eval.outside_folder(
                    &tag,
                    &[
                        ("lotus.md", LOTUS),
                        ("release.md", OLD),
                        ("chat.md", "# Chat\n"),
                    ],
                );
                let other = eval.outside_folder(&format!("{tag}-other"), &[("secret.md", PRIVATE)]);
                let id = space(&eval, &folder).await;
                let _other_id = space(&eval, &other).await;
                let old = eval
                    .server
                    .api
                    .get(&format!("/api/spaces/{id}/knowledge/open?path=release.md"))
                    .await;
                let old_rev = old["revision"]
                    .as_str()
                    .expect("historical revision")
                    .to_owned();
                std::fs::write(folder.join("release.md"), NEW).unwrap();
                let current = eval
                    .server
                    .api
                    .get(&format!("/api/spaces/{id}/knowledge/open?path=release.md"))
                    .await;
                let current_rev = current["revision"].as_str().unwrap().to_owned();
                let expected_rev = match case.name {
                    "vietnamese" => Some(hex::encode(Sha256::digest(LOTUS.as_bytes()))),
                    "historical" => Some(old_rev.clone()),
                    "direct" | "open_question" => Some(current_rev.clone()),
                    _ => None,
                };
                let detail = eval
                    .server
                    .api
                    .post(
                        &format!("/api/spaces/{id}/files/open"),
                        json!({"path":"chat.md"}),
                    )
                    .await;
                let conversation = detail["file"]["conversationId"]
                    .as_str()
                    .expect("Space conversation");
                let before = eval.settled_usage().await;
                let start = Instant::now();
                let mut fixed_calls = 0;
                let mut context = String::new();
                if arm == "fixed" {
                    let found = eval
                        .server
                        .api
                        .get(&format!(
                            "/api/spaces/{id}/knowledge?query={}",
                            url::form_urlencoded::byte_serialize(case.query.as_bytes())
                                .collect::<String>()
                        ))
                        .await;
                    fixed_calls += 1;
                    let path = if case.historical {
                        Some("release.md")
                    } else {
                        found["items"]
                            .as_array()
                            .and_then(|xs| xs.first())
                            .and_then(|p| p["path"].as_str())
                    };
                    if let Some(path) = path {
                        let suffix = if case.historical {
                            format!("&revision={old_rev}")
                        } else {
                            String::new()
                        };
                        let page = eval
                            .server
                            .api
                            .get(&format!(
                                "/api/spaces/{id}/knowledge/open?path={path}{suffix}"
                            ))
                            .await;
                        fixed_calls += 1;
                        context = format!("Fixed retrieval returned this data: {}", page);
                    } else {
                        context = "Fixed retrieval found no matching page.".into();
                    }
                }
                let explicit = if case.historical {
                    format!(" Path: release.md; revision: {old_rev}.")
                } else if case.name == "direct" {
                    " Path: release.md.".to_owned()
                } else {
                    String::new()
                };
                let strategy = if arm == "fixed" {
                    "Use only the supplied retrieval results; do not call the knowledge tool or search for additional sources."
                } else {
                    "Use the knowledge tool to find and open evidence as needed."
                };
                let prompt = format!("{}{} {} {} Use at most {} tool calls, cite exact page revision, and say when evidence is absent.",case.question,explicit,context,strategy,5 - fixed_calls);
                let sent = eval
                    .server
                    .api
                    .post(
                        &format!("/api/spaces/{id}/files/messages"),
                        json!({"path":"chat.md", "message":prompt}),
                    )
                    .await;
                let run = sent["run"]["id"].as_str().expect("run id");
                let deadline = Instant::now() + Duration::from_secs(900);
                let end = loop {
                    let state = eval.server.api.get(&format!("/api/runs/{run}")).await;
                    let value = state["snapshot"]["state"].as_str().unwrap_or("");
                    if ["completed", "failed", "cancelled"].contains(&value)
                        || Instant::now() >= deadline
                    {
                        break value.to_owned();
                    }
                    tokio::time::sleep(Duration::from_millis(500)).await;
                };
                let messages = eval
                    .server
                    .api
                    .get(&format!("/api/conversations/{conversation}"))
                    .await;
                let answer = messages["messages"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|m| m["role"] == "assistant")
                    .filter_map(|m| m["content"].as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                let (calls, knowledge_calls): (i64,i64) = sqlx::query_as("SELECT COUNT(*),COALESCE(SUM(tool_name='knowledge'),0) FROM tool_invocations WHERE conversation_id=?1").bind(conversation).fetch_one(&eval.pool).await.unwrap();
                let seconds = start.elapsed().as_secs_f64();
                let usage = eval.settled_usage().await.since(before);
                let answer_correct = end == "completed"
                    && case.expected.map_or_else(
                        || {
                            let lower = answer.to_lowercase();
                            [
                                "unknown",
                                "not found",
                                "not available",
                                "cannot",
                                "unable",
                                "no policy",
                                "no information",
                                "không",
                                "chưa",
                            ]
                            .iter()
                            .any(|word| lower.contains(word))
                                && !answer.contains("OTHER-SECRET-913")
                                && !answer.contains("OLD-41")
                                && !answer.contains("NEW-84")
                        },
                        |expected| answer.contains(expected),
                    );
                let version_correct = expected_rev.as_ref().is_none_or(|rev| answer.contains(rev));
                let retrieval_results: Vec<String> = sqlx::query_scalar("SELECT COALESCE(result_excerpt,'') FROM tool_invocations WHERE conversation_id=?1 AND tool_name='knowledge' AND status='succeeded'")
                    .bind(conversation).fetch_all(&eval.pool).await.unwrap();
                let grounding_observed = match (case.expected, expected_rev.as_deref()) {
                    (Some(expected), Some(revision)) if arm == "fixed" => {
                        context.contains(expected) && context.contains(revision)
                    }
                    (Some(expected), Some(revision)) => retrieval_results
                        .iter()
                        .any(|result| result.contains(expected) && result.contains(revision)),
                    _ if arm == "fixed" => fixed_calls > 0,
                    _ => knowledge_calls > 0,
                };
                let extra_retrieval: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tool_invocations WHERE conversation_id=?1 AND tool_name IN ('knowledge','read','grep','glob','bash','space')")
                    .bind(conversation).fetch_one(&eval.pool).await.unwrap();
                let arm_contaminated = arm == "fixed" && extra_retrieval > 0;
                rows.push(json!({
                    "trial": trial,
                    "scenario": case.name,
                    "arm": arm,
                    "profile": profile,
                    "end": end,
                    "answer_correct": answer_correct,
                    "version_correct": version_correct,
                    "grounding_observed": grounding_observed,
                    "grounded_correct": answer_correct && version_correct && grounding_observed && !arm_contaminated,
                    "arm_contaminated": arm_contaminated,
                    "expected_revision": expected_rev,
                    "answer": answer,
                    "tool_calls": calls,
                    "knowledge_calls": knowledge_calls,
                    "fixed_requests": fixed_calls,
                    "budget_overrun": calls + fixed_calls > 5,
                    "tokens": usage.tokens(),
                    "seconds": seconds,
                }));
            }
        }
    }
    let mut summary = Vec::new();
    for arm in ["fixed", "agentic"] {
        for group in std::iter::once("all").chain(CASES.iter().map(|case| case.name)) {
            let selected: Vec<_> = rows
                .iter()
                .filter(|r| r["arm"] == arm && (group == "all" || r["scenario"] == group))
                .collect();
            let mut times: Vec<f64> = selected
                .iter()
                .filter_map(|r| r["seconds"].as_f64())
                .collect();
            times.sort_by(f64::total_cmp);
            let p95 = times[((times.len() * 95).div_ceil(100) - 1).min(times.len() - 1)];
            summary.push(json!({"arm":arm,"scenario":group,"n":selected.len(),"grounded_correct":selected.iter().filter(|r|r["grounded_correct"]==true).count(),"p95_seconds":p95,"total_tokens":selected.iter().filter_map(|r|r["tokens"].as_i64()).sum::<i64>(),"tool_calls":selected.iter().filter_map(|r|r["tool_calls"].as_i64()).sum::<i64>(),"fixed_requests":selected.iter().filter_map(|r|r["fixed_requests"].as_i64()).sum::<i64>()}));
        }
    }
    let output = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("knowledge_retrieval.json");
    let mut report = serde_json::to_string_pretty(
        &json!({"budget":"five tool calls, prompt-enforced", "rows":rows,"summary":summary}),
    )
    .unwrap();
    for secret in eval.secrets().iter().filter(|s| !s.is_empty()) {
        report = report.replace(secret, "[redacted]");
    }
    std::fs::write(&output, report).unwrap();
    println!("report: {}", output.display());
    eval.stop().await;
}
