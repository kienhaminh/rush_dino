use super::{question_spec, QUESTION_CHARS};
use crate::input_validation::validate_input_spec;

#[test]
fn the_longest_question_an_agent_may_ask_can_be_put_to_the_user() {
    let question: String = "Which option does the user want? "
        .repeat(40)
        .chars()
        .take(QUESTION_CHARS)
        .collect();
    let spec = question_spec("scout", &question);

    validate_input_spec(&spec).expect("a valid question card");
    assert!(
        serde_json::to_string(&spec).unwrap().contains(&question),
        "the card shows the whole question"
    );
}

#[test]
fn the_question_card_title_says_what_was_asked() {
    let short = question_spec("scout", "Which shell does the user use?");
    assert_eq!(short.title, "scout asks: Which shell does the user use?");

    let question: String = "Which option does the user want? "
        .repeat(40)
        .chars()
        .take(QUESTION_CHARS)
        .collect();
    let long = question_spec("scout", &question);
    validate_input_spec(&long).expect("a valid question card");
    assert!(long
        .title
        .starts_with("scout asks: Which option does the user want?"));
    assert!(long.title.ends_with('\u{2026}'), "{}", long.title);
}

/// Leaves the first question waiting forever, or with `cancel_first` reports it cancelled and
/// notifies `cancelled`; answers every later one with `fish`; records the requests it was told
/// to withdraw.
#[derive(Default)]
struct Broker {
    cancel_first: bool,
    cancelled: tokio::sync::Notify,
    asked: std::sync::Mutex<usize>,
    withdrawn: std::sync::Mutex<Vec<String>>,
    requests: std::sync::Mutex<Vec<String>>,
}

#[async_trait::async_trait]
impl crate::system_broker::SystemBroker for Broker {
    async fn execute_shell(
        &self,
        _request: crate::system_broker::ShellExecRequest,
    ) -> rushdino_common::Result<crate::system_broker::ShellExecResult> {
        unreachable!("ask_main runs no shell")
    }

    async fn request_user_input(
        &self,
        request: crate::system_broker::InputRequest,
    ) -> rushdino_common::Result<crate::system_broker::InputRequestResult> {
        self.requests.lock().unwrap().push(request.request_id);
        let first = {
            let mut asked = self.asked.lock().unwrap();
            *asked += 1;
            *asked == 1
        };
        if first && self.cancel_first {
            self.cancelled.notify_one();
            return Ok(crate::system_broker::InputRequestResult {
                status: crate::system_broker::InputRequestStatus::Cancelled,
                values: None,
            });
        }
        if first {
            std::future::pending::<()>().await;
        }
        Ok(crate::system_broker::InputRequestResult {
            status: crate::system_broker::InputRequestStatus::Submitted,
            values: Some(serde_json::json!({"answer": "fish"})),
        })
    }

    async fn withdraw_user_input(&self, request_id: &str) -> rushdino_common::Result<()> {
        self.withdrawn.lock().unwrap().push(request_id.to_owned());
        Ok(())
    }
}

fn scout() -> crate::tools::bash::ToolExecutionContext {
    crate::tools::bash::ToolExecutionContext {
        actor_id: "scout".to_owned(),
        session_id: Some("session".to_owned()),
        conversation_id: Some("conversation".to_owned()),
        run_id: Some("run".to_owned()),
        delegation_depth: 1,
        workspace_override: None,
        root_run_id: None,
        root_chat: None,
        parent_context: None,
        ws_event_tx: None,
    }
}

async fn eventually(what: &str, check: impl Fn() -> bool) {
    for _ in 0..200 {
        if check() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("timed out waiting for {what}");
}

#[tokio::test]
async fn a_question_whose_waiting_call_is_dropped_can_reach_the_user_again() {
    use crate::tool_registry::Tool;

    let home = tempfile::tempdir().expect("temp home");
    let pool = rushdino_common::db::init_pool(&home.path().join("data.db"))
        .await
        .expect("pool");
    rushdino_common::db::run_migrations(&pool)
        .await
        .expect("migrations");
    let broker = std::sync::Arc::new(Broker::default());
    let tool = std::sync::Arc::new(super::AskMainTool::new(
        std::sync::Arc::new(pool),
        None,
        broker.clone(),
    ));
    let question = serde_json::json!({"question": "Which shell does the user use?"});

    // The kill switch drops the delegation while the question waits for the user.
    let waiting = tokio::spawn({
        let tool = tool.clone();
        let question = question.clone();
        crate::tools::bash::with_tool_execution_context(scout(), async move {
            tool.execute(question).await
        })
    });
    eventually("the question to reach the user", || {
        *broker.asked.lock().unwrap() == 1
    })
    .await;
    waiting.abort();
    let _ = waiting.await;
    eventually("the waiting card to be withdrawn", || {
        *broker.withdrawn.lock().unwrap() == broker.requests.lock().unwrap()[..1]
    })
    .await;

    let again = crate::tools::bash::with_tool_execution_context(scout(), tool.execute(question))
        .await
        .expect("ask_main");
    let again: serde_json::Value = serde_json::from_str(&again).expect("JSON");
    assert_eq!(again["askedUser"], true, "{again}");
    assert_eq!(again["answer"], "fish", "{again}");
}

#[tokio::test]
async fn a_question_dropped_while_its_cancelled_card_is_recorded_can_reach_the_user_again() {
    use crate::tool_registry::Tool;

    let home = tempfile::tempdir().expect("temp home");
    let pool = rushdino_common::db::init_pool(&home.path().join("data.db"))
        .await
        .expect("pool");
    rushdino_common::db::run_migrations(&pool)
        .await
        .expect("migrations");
    let broker = std::sync::Arc::new(Broker {
        cancel_first: true,
        ..Broker::default()
    });
    let tool = std::sync::Arc::new(super::AskMainTool::new(
        std::sync::Arc::new(pool),
        None,
        broker.clone(),
    ));
    let question = serde_json::json!({"question": "Which shell does the user use?"});

    // Stopping the run cancels the card and drops the delegation while ask_main records it.
    let asking = tokio::spawn({
        let tool = tool.clone();
        let question = question.clone();
        crate::tools::bash::with_tool_execution_context(scout(), async move {
            tool.execute(question).await
        })
    });
    broker.cancelled.notified().await;
    asking.abort();
    let _ = asking.await;
    eventually("the cancelled card to be withdrawn", || {
        *broker.withdrawn.lock().unwrap() == broker.requests.lock().unwrap()[..1]
    })
    .await;

    let again = crate::tools::bash::with_tool_execution_context(scout(), tool.execute(question))
        .await
        .expect("ask_main");
    let again: serde_json::Value = serde_json::from_str(&again).expect("JSON");
    assert_eq!(again["askedUser"], true, "{again}");
    assert_eq!(again["answer"], "fish", "{again}");
}

#[tokio::test]
async fn a_workflow_session_does_not_put_its_question_to_the_user() {
    use crate::tool_registry::Tool;

    let home = tempfile::tempdir().expect("temp home");
    let pool = rushdino_common::db::init_pool(&home.path().join("data.db"))
        .await
        .expect("pool");
    rushdino_common::db::run_migrations(&pool)
        .await
        .expect("migrations");
    sqlx::query(
        "INSERT INTO conversations (id, title, kind, owner_id, source, created_at, updated_at) \
         VALUES ('workflow-session-a1', 'Workflow session: n1', 'agent', 'local', \
         'workflow_session', '2026-10-20T00:00:00Z', '2026-10-20T00:00:00Z')",
    )
    .execute(&pool)
    .await
    .expect("workflow session");
    let broker = std::sync::Arc::new(Broker::default());
    let tool = super::AskMainTool::new(std::sync::Arc::new(pool), None, broker.clone());
    let session = crate::tools::bash::ToolExecutionContext {
        session_id: Some("workflow-session-a1".to_owned()),
        conversation_id: Some("workflow-session-a1".to_owned()),
        run_id: Some("a1".to_owned()),
        ..scout()
    };

    let asked = crate::tools::bash::with_tool_execution_context(
        session,
        tool.execute(serde_json::json!({"question": "Which shell does the user use?"})),
    )
    .await
    .expect("ask_main");
    let asked: serde_json::Value = serde_json::from_str(&asked).expect("JSON");
    assert_eq!(asked["askedUser"], false, "{asked}");
    assert!(asked["answer"].is_null(), "{asked}");
    assert!(
        asked["note"]
            .as_str()
            .unwrap_or_default()
            .contains("Workflow"),
        "{asked}"
    );
    assert_eq!(*broker.asked.lock().unwrap(), 0, "the user was asked");
}

#[tokio::test]
async fn without_an_evaluator_main_neither_guesses_nor_asks_the_user() {
    use crate::tool_registry::Tool;

    let home = tempfile::tempdir().expect("temp home");
    let pool = rushdino_common::db::init_pool(&home.path().join("data.db"))
        .await
        .expect("pool");
    rushdino_common::db::run_migrations(&pool)
        .await
        .expect("migrations");
    let asker = crate::main_questions::Asker {
        project_id: None,
        agent_id: "scout".to_owned(),
        conversation_id: None,
        run_id: None,
    };
    crate::main_questions::MainQuestions::new(pool.clone())
        .answered(&asker, "Which editor does the user prefer?", "Helix", &[])
        .await
        .expect("an earlier answer");
    let broker = std::sync::Arc::new(Broker::default());
    let tool = super::AskMainTool::new(std::sync::Arc::new(pool), None, broker.clone());

    let asked = crate::tools::bash::with_tool_execution_context(
        scout(),
        tool.execute(serde_json::json!({"question": "Which editor theme does the user like?"})),
    )
    .await
    .expect("ask_main");
    let asked: serde_json::Value = serde_json::from_str(&asked).expect("JSON");
    assert_eq!(asked["askedUser"], false, "{asked}");
    assert!(asked["answer"].is_null(), "{asked}");
    assert!(
        asked["note"]
            .as_str()
            .unwrap_or_default()
            .contains("evaluator is unavailable"),
        "{asked}"
    );
    assert_eq!(*broker.asked.lock().unwrap(), 0, "the user was asked");
}
