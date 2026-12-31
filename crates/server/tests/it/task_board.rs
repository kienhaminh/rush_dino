use crate::support::tool_llm::ToolHarness;
use serde_json::{json, Value};
use std::{sync::Arc, time::Duration};

async fn wait_for_status(h: &ToolHarness, n: usize, state: &str) -> Vec<Value> {
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let board = h.api.get("/api/tasks").await;
            let rows = board.as_array().expect("Board tasks");
            if rows.len() == n && rows.iter().all(|t| t["deliveryStatus"] == state) {
                return rows.clone();
            }
            assert!(
                rows.iter().all(|t| t["deliveryStatus"] != "blocked"
                    && t["waitingReason"] != "Task interrupted. Check the run before resuming."),
                "{rows:?}"
            );
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    })
    .await
    .expect("task status")
}

#[tokio::test]
async fn two_same_chat_tasks_overlap_without_blocking_chat_or_copying_history() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |c| c.dreaming.scheduled = false).await;
    let barrier = h
        .llm
        .pause_every_request_containing("Work on this saved task.");
    *h.llm.responder.lock().unwrap() = Some(Arc::new(|body| {
        let s = body["messages"].to_string();
        s.contains("Work on this saved task.").then(|| {
            if s.contains("alpha-goal") {
                "alpha-result".to_owned()
            } else {
                "beta-result".to_owned()
            }
        })
    }));
    let result = h
        .tool(
            "desktop",
            "tasks",
            json!({"action":"create","objective_key":"1","text":"alpha-goal"}),
        )
        .await;
    assert!(result.contains("task_id"), "{result}");
    assert!(
        result.contains("reply_owner")
            && !result.contains("coordinator")
            && result.contains("after this turn ends")
            && result.contains("Board ⏳"),
        "{result}"
    );
    let result = h
        .tool(
            "desktop",
            "tasks",
            json!({"action":"create","objective_key":"1","text":"beta-goal"}),
        )
        .await;
    assert!(result.contains("task_id"), "{result}");
    tokio::time::timeout(Duration::from_secs(20), barrier.wait_for_matching(2))
        .await
        .unwrap();
    let list = h.tool("desktop", "tasks", json!({"action":"list"})).await;
    assert!(
        !list.contains("reply_owner") && !list.contains("Board ⏳"),
        "{list}"
    );
    assert_eq!(list.matches("in_progress").count(), 2, "{list}");
    barrier.release();
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let rows = h.api.get("/api/tasks").await;
            if rows
                .as_array()
                .unwrap()
                .iter()
                .any(|t| t["status"] == "in_review")
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
    barrier.release();
    let rows = wait_for_status(&h, 2, "sent").await;
    assert_ne!(
        rows[0]["executionConversationId"],
        rows[1]["executionConversationId"]
    );
    for result in ["alpha-result", "beta-result"] {
        let ids:Vec<String>=sqlx::query_scalar("SELECT conversation_id FROM messages WHERE instr(content,?)>0 AND role='assistant' AND conversation_id='desktop'").bind(result).fetch_all(&*h.state.pool()).await.unwrap();
        assert_eq!(ids, ["desktop"]);
    }
    let prompts: Vec<_> = h
        .requests
        .lock()
        .unwrap()
        .iter()
        .filter(|b| {
            b["messages"]
                .to_string()
                .contains("Work on this saved task.")
        })
        .cloned()
        .collect();
    assert_eq!(prompts.len(), 2);
    assert_eq!(
        prompts[0]["messages"][0]["content"],
        prompts[1]["messages"][0]["content"]
    );
    for prompt in prompts {
        let s = prompt["messages"].to_string();
        assert_ne!(s.contains("alpha-goal"), s.contains("beta-goal"));
        assert_eq!(s.matches("# Identity").count(), 1);
    }
    h.stop().await;
}

#[tokio::test]
async fn only_targeted_answers_resume_work_and_preserve_prior_questions() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |c| c.dreaming.scheduled = false).await;
    *h.llm.tool_responder.lock().unwrap() = Some(Arc::new(|body| {
        let last = body["messages"].as_array()?.last()?["content"].as_str()?;
        if !last.contains("Work on this saved task.") || last.contains("green-flag") {
            return None;
        }
        let question = if last.contains("weekday") {
            "Pick a colour"
        } else {
            "Pick a date"
        };
        Some(json!({"tool":"tasks","args":{"action":"ask","text":question}}))
    }));
    *h.llm.responder.lock().unwrap() = Some(Arc::new(|body| {
        let text = body["messages"].to_string();
        text.contains("Work on this saved task.").then(|| {
            if ["Pick a date", "weekday", "Pick a colour", "green-flag"]
                .iter()
                .all(|s| text.contains(s))
            {
                "all-decisions".into()
            } else {
                "missing-context".into()
            }
        })
    }));
    let result = h
        .tool(
            "desktop",
            "tasks",
            json!({"action":"create","objective_key":"1","text":"confirm the date and colour"}),
        )
        .await;
    assert!(result.contains("task_id"), "{result}");
    for (question, answer) in [("Pick a date", "weekday"), ("Pick a colour", "green-flag")] {
        let rows = wait_for_status(&h, 1, "sent").await;
        assert_eq!(rows[0]["waitingReason"], question, "{rows:?}");
        let reply = json!({"conversationId":"desktop","requestId":uuid::Uuid::new_v4().to_string(),"questionId":rows[0]["questionId"],"message":answer});
        let first = h.api.post("/api/runs", reply.clone()).await;
        let second = h.api.post("/api/runs", reply).await;
        assert_eq!(first["id"], second["id"]);
    }
    let rows = wait_for_status(&h, 1, "sent").await;
    assert_eq!(rows[0]["result"], "all-decisions", "{rows:?}");
    h.stop().await;
}

#[tokio::test]
async fn child_output_must_be_seen_before_publishing_parent_result() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |c| c.dreaming.scheduled = false).await;
    let peer=h.api.post("/api/bots",json!({"name":"reviewer","description":"editor","systemPrompt":"Check headline accuracy.","inboxEnabled":true,"create":true,"greet":false})).await;
    *h.llm.tool_responder.lock().unwrap() = Some(Arc::new(|body| {
        let last = body["messages"].as_array()?.last()?;
        let text = last["content"].as_str()?;
        if text.contains("Work on this saved task.")
            && text.contains("parent-goal")
            && !text.contains("evidence-verified")
        {
            return Some(json!({"tool":"manage_bots","args":{"action":"search","query":"editor"}}));
        }
        if last["role"] != "tool" {
            return None;
        }
        let found: Value = serde_json::from_str(text).ok()?;
        // Grouping a child and requiring its result are separate decisions.
        if found["goal"] == "child-goal" {
            let child_id = found["task_id"].as_str()?;
            return Some(
                json!({"tool":"tasks","args":{"action":"wait_for","depends_on":[child_id]}}),
            );
        }
        let id = found["items"][0]["bot_id"].as_str()?;
        Some(
            json!({"tool":"tasks","args":{"action":"child","objective_key":"sub","text":"child-goal","bot_id":id}}),
        )
    }));
    *h.llm.responder.lock().unwrap() = Some(Arc::new(|body| {
        let text = body["messages"].to_string();
        if text.contains("Review this delegated submission.") {
            return Some(
                if text.contains("missing-evidence") {
                    json!({"decision":"request_changes","feedback":"check the original source"})
                } else {
                    json!({"decision":"accept"})
                }
                .to_string(),
            );
        }
        if !text.contains("Work on this saved task.") {
            return None;
        }
        Some(
            if text.contains("Check headline accuracy.") {
                if text.contains("check the original source") {
                    "evidence-verified"
                } else {
                    "missing-evidence"
                }
            } else if text.contains("evidence-verified") {
                "final-result"
            } else {
                "premature"
            }
            .into(),
        )
    }));
    let result = h
        .tool(
            "desktop",
            "tasks",
            json!({"action":"create","objective_key":"1","text":"parent-goal"}),
        )
        .await;
    assert!(result.contains("task_id"), "{result}");
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let board = h.api.get("/api/tasks").await;
            let rows = board.as_array().unwrap();
            if rows.iter().any(|r| r["deliveryStatus"] == "sent") {
                assert_eq!(rows.len(), 2);
                let parent = rows.iter().find(|r| r["parentTaskId"].is_null()).unwrap();
                let child = rows.iter().find(|r| !r["parentTaskId"].is_null()).unwrap();
                assert_eq!(parent["dependsOn"], json!([child["taskId"]]));
                assert_eq!(parent["result"], "final-result", "{rows:?}");
                assert_eq!(child["result"], "evidence-verified");
                assert_eq!(child["assigneeBotId"], peer["id"]);
                assert_eq!(child["status"], "done");
                assert_eq!(child["reviews"][0]["feedback"], "check the original source");
                assert_eq!(child["reviews"][1]["result"], "evidence-verified");
                assert!(child["reviews"][1]["approvedAt"].is_number());
                assert!(child["deliveryStatus"].is_null());
                break;
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    })
    .await
    .unwrap();
    h.stop().await;
}

#[tokio::test]
async fn peer_assignments_return_one_coordinator_synthesis_to_the_operator() {
    check_coordinator(false).await;
}

#[tokio::test]
async fn self_then_peer_across_tool_batches_return_one_synthesis() {
    check_coordinator(true).await;
}

async fn check_coordinator(mixed: bool) {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |c| c.dreaming.scheduled = false).await;
    let peer=h.api.post("/api/bots",json!({"name":"reviewer","description":"editor","systemPrompt":"Check headline accuracy.","inboxEnabled":true,"create":true,"greet":false})).await;
    let peer_id = peer["id"].as_str().unwrap();
    sqlx::query(
        "INSERT INTO memory_lessons(id,owner,content,provenance,updated_at) VALUES
        ('worker-note',?1,'alpha goal specialist marker','test','now'),
        ('source-note','local','alpha goal requester marker','test','now')",
    )
    .bind(peer_id)
    .execute(&*h.state.pool())
    .await
    .unwrap();
    if mixed {
        *h.llm.tool_responder.lock().unwrap() = Some(Arc::new(|body| {
            let last = body["messages"].as_array()?.last()?["content"].as_str()?;
            if !last.contains("Coordinate the completed assignments.") {
                return None;
            }
            let data = last
                .lines()
                .filter_map(|line| serde_json::from_str::<Value>(line).ok())
                .find(|v| v["children"].is_array())?;
            let report = data["children"]
                .as_array()?
                .iter()
                .find(|c| c["result"]["preview"] == true)?;
            Some(
                json!({"tool":"tasks","args":{"action":"read_result","task_id":report["task_id"],"revision":report["revision"],"offset":report["result"]["omitted_from"]}}),
            )
        }));
    }
    *h.llm.responder.lock().unwrap() = Some(Arc::new(move |body| {
        let messages = body["messages"].to_string();
        if messages.contains("Review this delegated submission.") {
            return Some(json!({"decision":"accept"}).to_string());
        }
        if !messages.contains("Work on this saved task.") {
            return None;
        }
        if messages.contains("Coordinate the completed assignments.") {
            return Some(
                if messages.contains("source-a") && messages.contains("source-b") {
                    "coordinator-synthesis".to_owned()
                } else {
                    "missing-evidence".to_owned()
                },
            );
        }
        if mixed && messages.contains("alpha-goal") {
            return Some(format!("{}source-a{}", "đ".repeat(2100), "z".repeat(1100)));
        }
        Some(
            if messages.contains("alpha-goal") {
                "source-a"
            } else {
                "source-b"
            }
            .to_owned(),
        )
    }));
    let first = json!({"tool":"tasks","args":{"action":"create","objective_key":"1","user_delivery":(!mixed).then_some("chat"),"brief":"Proposal and sample script","text":"alpha-goal","bot_id":(!mixed).then_some(peer_id)}});
    let second = json!({"tool":"tasks","args":{"action":"create","objective_key":"2","brief":"Proposal and sample script","text":"beta-goal","bot_id":peer_id}});
    let request = if mixed {
        json!({"steps":[[first],[second]]})
    } else {
        json!({"calls":[first,second]})
    };
    let handoff = if mixed {
        "private working copy [evidence](https://example.org/reports/verified)"
    } else {
        "Board ⏳"
    };
    h.llm
        .final_replies
        .lock()
        .unwrap()
        .insert(request.to_string(), handoff.to_owned());
    h.text_turn("desktop", &request.to_string()).await;
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let board = h.api.get("/api/tasks").await;
            let rows = board.as_array().unwrap();
            if let Some(root) = rows.iter().find(|r| r["deliveryStatus"] == "sent") {
                assert_eq!(rows.len(), 3, "{rows:?}");
                assert!(root["parentTaskId"].is_null());
                assert_eq!(root["goal"], "Proposal and sample script");
                assert_eq!(root["result"], "coordinator-synthesis");
                assert!(rows
                    .iter()
                    .filter(|t| t["taskId"] != root["taskId"])
                    .all(|t| t["parentTaskId"] == root["taskId"] && t["deliveryStatus"].is_null()));
                break;
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    })
    .await
    .expect("coordinator delivery");
    let messages: Vec<String> = sqlx::query_scalar(
        "SELECT content FROM messages WHERE conversation_id='desktop'
        AND role='assistant' AND (content LIKE 'private working copy%' OR content IN ('done','source-a','source-b') OR instr(content,'coordinator-synthesis')>0)",
    )
    .fetch_all(&*h.state.pool())
    .await
    .unwrap();
    assert_eq!(messages.len(), 1);
    assert!(messages[0].contains("coordinator-synthesis"));
    {
        let requests = h.requests.lock().unwrap();
        let direct = requests
            .iter()
            .find(|r| {
                r["messages"].as_array().is_some_and(|messages| {
                    messages.iter().any(|m| {
                        m["role"] == "tool"
                            && m["content"].as_str().is_some_and(|s| {
                                s.contains("reply_owner")
                                    && s.contains("coordinator")
                                    && s.contains("after this turn ends")
                                    && s.contains("Do not poll")
                                    && s.contains("Board ⏳")
                            })
                    })
                })
            })
            .expect("Board ownership returned after delegation");
        assert!(!direct["tools"].to_string().contains("Board ⏳"));
        let turns: Vec<_> = requests
            .iter()
            .filter(|r| {
                r["messages"]
                    .to_string()
                    .contains("Work on this saved task.")
            })
            .collect();
        assert_eq!(turns.len(), if mixed { 4 } else { 3 });
        let coordinator = turns
            .iter()
            .find(|r| {
                r["messages"]
                    .to_string()
                    .contains("Coordinate the completed assignments.")
            })
            .unwrap();
        if mixed {
            assert!(!coordinator["messages"].to_string().contains("source-a"));
        }
        let prompt = coordinator["messages"].to_string();
        if mixed {
            assert!(prompt.contains("working_draft") && prompt.contains(handoff));
        } else {
            assert!(!prompt.contains("Board ⏳"));
        }
        assert!(prompt.contains("Proposal and sample script"));
        for worker in turns.iter().filter(|r| {
            !r["messages"]
                .to_string()
                .contains("Coordinate the completed assignments.")
        }) {
            assert!(!worker["messages"]
                .to_string()
                .contains("Proposal and sample script"));
        }
        let tools = coordinator["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0]["function"]["name"], "tasks");
        assert_eq!(
            tools[0]["function"]["parameters"]["properties"]["action"]["enum"],
            json!(["read_result"])
        );
        for review in requests.iter().filter(|r| {
            r["messages"]
                .to_string()
                .contains("Review this delegated submission.")
        }) {
            // The reviewer sees the notes behind the work it reviews, whoever took them.
            let review = review["messages"].to_string();
            for marker in ["specialist marker", "requester marker"] {
                assert_eq!(review.contains(marker), review.contains("alpha-goal"));
            }
        }
        let mut worker_system = None;
        for request in turns {
            assert!(!request["tools"].to_string().contains("reply_owner"));
            let prompt = request["messages"].to_string();
            assert_eq!(prompt.matches("# Identity").count(), 1);
            assert_eq!(prompt.matches("# Operating Principles").count(), 1);
            if prompt.contains("Check headline accuracy.") {
                assert_ne!(prompt.contains("alpha-goal"), prompt.contains("beta-goal"));
                for marker in ["specialist marker", "requester marker"] {
                    assert_eq!(prompt.contains(marker), prompt.contains("alpha-goal"));
                }
                assert!(!request["tools"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|tool| tool["function"]["name"] == "memory"));
                let tools = request["tools"].as_array().unwrap();
                let directory = tools
                    .iter()
                    .find(|t| t["function"]["name"] == "manage_bots")
                    .unwrap();
                let fields = &directory["function"]["parameters"]["properties"];
                assert_eq!(fields["action"]["oneOf"].as_array().unwrap().len(), 1);
                assert_eq!(fields["action"]["oneOf"][0]["const"], "search");
                assert!(fields.get("system_prompt").is_none());
                let tasks = tools
                    .iter()
                    .find(|t| t["function"]["name"] == "tasks")
                    .unwrap();
                let fields = &tasks["function"]["parameters"]["properties"];
                assert_eq!(
                    fields["action"]["enum"],
                    json!([
                        "list",
                        "child",
                        "ask",
                        "wait_until",
                        "wait_for",
                        "pause",
                        "read_result"
                    ])
                );
                assert!(fields.get("task_id").is_some());
                let system = &request["messages"][0]["content"];
                assert!(system.as_str().unwrap().contains("# Identity"));
                if let Some(previous) = worker_system.replace(system) {
                    assert_eq!(previous, system);
                }
            }
        }
        assert!(worker_system.is_some());
    }
    h.stop().await;
}

#[tokio::test]
async fn coordinator_reports_a_paused_worker_then_follows_up_after_a_targeted_answer() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |c| c.dreaming.scheduled = false).await;
    let peer=h.api.post("/api/bots",json!({"name":"editor","description":"editor","systemPrompt":"Check headlines.","inboxEnabled":true,"create":true,"greet":false})).await;
    *h.llm.tool_responder.lock().unwrap() = Some(Arc::new(|body| {
        let last = body["messages"].as_array()?.last()?["content"].as_str()?;
        (last.contains("Work on this saved task.")
            && !last.contains("Coordinate the ")
            && !last.contains("confirmed-date"))
        .then(|| json!({"tool":"tasks","args":{"action":"pause","text":"missing-date"}}))
    }));
    *h.llm.responder.lock().unwrap() = Some(Arc::new(|body| {
        let messages = body["messages"].to_string();
        if messages.contains("Review this delegated submission.") {
            return Some(json!({"decision":"accept"}).to_string());
        }
        if !messages.contains("Work on this saved task.") {
            return None;
        }
        let reply = if messages.contains("Coordinate the blocked assignments.")
            && messages.contains("missing-date")
        {
            "coordinator-question"
        } else if messages.contains("Coordinate the completed assignments.")
            && messages.contains("peer-reviewed")
            && messages.contains("coordinator-question")
            && messages.contains("confirmed-date")
        {
            "coordinator-final"
        } else if messages.contains("confirmed-date")
            && messages.contains("missing-date")
            && !messages.contains("coordinator-question")
        {
            "peer-reviewed"
        } else {
            "waiting"
        };
        Some(reply.to_owned())
    }));
    let admitted = h
        .tool(
            "desktop",
            "tasks",
            json!({"action":"create","objective_key":"1","user_delivery":"chat","brief":"Proposal and sample script","text":"review date","bot_id":peer["id"]}),
        )
        .await;
    assert!(admitted.contains("task_id"), "{admitted}");
    for expected in ["coordinator-question", "coordinator-final"] {
        tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                let delivered:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM messages WHERE conversation_id='desktop' AND role='assistant' AND instr(content,?)>0)")
                    .bind(expected).fetch_one(&*h.state.pool()).await.unwrap();
                if delivered { break; }
                tokio::time::sleep(Duration::from_millis(40)).await;
            }
        }).await.expect("coordinator message");
        if expected == "coordinator-question" {
            let board = h.api.get("/api/tasks").await;
            let rows = board.as_array().unwrap();
            let worker = rows.iter().find(|t| !t["parentTaskId"].is_null()).unwrap();
            assert_eq!(worker["status"], "waiting");
            assert_eq!(worker["waitingReason"], "coordinator-question");
            assert!(worker["questionId"].is_string());
            h.api.post("/api/runs",json!({"conversationId":"desktop","requestId":uuid::Uuid::new_v4().to_string(),"questionId":worker["questionId"],"message":"confirmed-date"})).await;
        }
    }
    let deliveries: Vec<String> =
        sqlx::query_scalar("SELECT text FROM task_deliveries ORDER BY rowid")
            .fetch_all(&*h.state.pool())
            .await
            .unwrap();
    assert_eq!(deliveries.len(), 2);
    assert_eq!(deliveries[0], "coordinator-question");
    assert!(deliveries[1].contains("coordinator-final"));
    h.stop().await;
}

#[tokio::test]
async fn operator_reviews_only_current_submission_without_duplicate_delivery() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |c| c.dreaming.scheduled = false).await;
    *h.llm.responder.lock().unwrap() = Some(Arc::new(|body| {
        let text = body["messages"].to_string();
        text.contains("Work on this saved task.").then(|| {
            if text.contains("add a deadline") {
                "proposal-v2".into()
            } else {
                "proposal-v1".into()
            }
        })
    }));
    let result = h
        .tool(
            "desktop",
            "tasks",
            json!({"action":"create","objective_key":"1","text":"draft a proposal"}),
        )
        .await;
    assert!(result.contains("task_id"), "{result}");
    let first = &wait_for_status(&h, 1, "sent").await[0];
    assert_eq!(first["status"], "in_review");
    assert_eq!(first["result"], "proposal-v1");
    let path = format!("/api/tasks/{}/review", first["taskId"].as_str().unwrap());
    let rev = &first["revision"];
    for invalid in [
        json!({"revision":rev,"decision":"request_changes","feedback":" "}),
        json!({"revision":rev,"decision":"accept","reviewer_bot_id":"main"}),
    ] {
        let (status, _) = h
            .api
            .call(reqwest::Method::POST, &path, Some(invalid))
            .await;
        assert!(status.is_client_error());
    }
    h.api
        .post(
            &path,
            json!({"revision":rev,"decision":"request_changes","feedback":"add a deadline"}),
        )
        .await;
    let next = &wait_for_status(&h, 1, "sent").await[0];
    assert_ne!(next["revision"], *rev);
    assert_eq!(next["result"], "proposal-v2");
    assert_eq!(next["reviews"][0]["feedback"], "add a deadline");
    let (status, _) = h
        .api
        .call(
            reqwest::Method::POST,
            &path,
            Some(json!({"revision":rev,"decision":"accept"})),
        )
        .await;
    assert_eq!(status, reqwest::StatusCode::CONFLICT);
    let done = h
        .api
        .post(
            &path,
            json!({"revision":next["revision"],"decision":"accept"}),
        )
        .await;
    assert_eq!(done["status"], "done");
    let submissions: Vec<String> =
        sqlx::query_scalar("SELECT text FROM task_deliveries WHERE task_id=? ORDER BY rowid")
            .bind(first["taskId"].as_str().unwrap())
            .fetch_all(&*h.state.pool())
            .await
            .unwrap();
    assert_eq!(submissions.len(), 2);
    for (delivery, version) in submissions.iter().zip(["proposal-v1", "proposal-v2"]) {
        assert!(
            delivery.contains(version) && delivery.contains("Board"),
            "{delivery}"
        );
    }
    h.stop().await;
}
