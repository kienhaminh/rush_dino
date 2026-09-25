use super::*;

fn assert_immediate(request: &str) {
    let d = detect_task_level(request);
    assert_eq!(
        d.strategy,
        HandlingStrategy::ImmediateResponse,
        "expected ImmediateResponse for: {request:?}\n  got: {:?} ({})",
        d.strategy,
        d.reasoning
    );
}

fn assert_inline(request: &str) {
    let d = detect_task_level(request);
    assert_eq!(
        d.strategy,
        HandlingStrategy::InlineTool,
        "expected InlineTool for: {request:?}\n  got: {:?} ({})",
        d.strategy,
        d.reasoning
    );
}

fn assert_board(request: &str) {
    let d = detect_task_level(request);
    assert_eq!(
        d.strategy,
        HandlingStrategy::PostToBoard,
        "expected PostToBoard for: {request:?}\n  got: {:?} ({})",
        d.strategy,
        d.reasoning
    );
}

// Scenario inputs are grouped by expected strategy to keep the classifier's
// examples together without registering one test for every sentence.
#[test]
fn immediate_response_examples() {
    for request in [
        "What does Option<T> mean in Rust?",
        "Can you explain how async/await works in JavaScript?",
        "How do I reverse a string in Python?",
        "What's the difference between stack and heap memory?",
        "When should I use a Mutex vs a RwLock?",
        "Give me an example of a closure in Rust.",
        "What does this error mean: cannot borrow as mutable?",
        "Can you explain what event sourcing is and why people use it?",
        "Can you explain what lifetimes are in Rust?",
        "How do I write a regex to match email addresses?",
    ] {
        assert_immediate(request);
    }
}

#[test]
fn inline_tool_examples() {
    for request in [
        "What is the latest version of Rust stable?",
        "What's the latest version of React right now?",
        "Is there any news about OpenAI this week?",
        "Can you read my Cargo.toml and tell me which dependencies I have?",
        "Check my .env file and tell me what environment variables are set.",
        "How much does Vercel's Pro plan cost at the moment?",
        "Any updates on the GitHub outage status right now?",
        "What's the latest news on the React ecosystem this week?",
    ] {
        assert_inline(request);
    }
}

#[test]
fn post_to_board_examples() {
    for request in [
        "Help me set up JWT authentication with refresh tokens and logout support.",
        "Implement the user profile feature — backend API, database schema, and frontend form.",
        "Audit all of our API endpoints for authentication gaps and missing rate limiting.",
        "Research the top 5 managed Postgres services, compare pricing and features, \
         and write a recommendation report for our team.",
        "Set up a CI/CD pipeline for our monorepo using GitHub Actions, \
         with separate jobs for linting, testing, and deployment.",
        "Refactor the authentication module to use the new provider interface.",
        "Migrate our database from PostgreSQL to SQLite and update all the queries.",
        "Design and implement a rate limiter middleware for the API gateway.",
        "I want to build a notification system for our app. \
         It should support email, push notifications, and in-app alerts. \
         Each notification type needs its own queue, retry logic on failure, \
         a dead-letter queue for poison messages, a dashboard to monitor delivery rates, \
         and user-level preferences so people can opt out of specific channels. \
         The whole thing should be production-ready with logging, metrics, and alerts.",
        "Review all our API endpoints and look for missing auth checks.",
        "Deploy the new release to production and verify the health checks pass.",
        "Configure Nginx as a reverse proxy for our Node.js app.",
    ] {
        assert_board(request);
    }
}

// ═══════════════════════════════════════════════════════════════════════
// SCENARIO D — Decision drives actual kanban board usage
//
// Simulates an assistant session: the agent processes a mix of real
// messages and only calls PostTaskTool for the ones that warrant it.
// ═══════════════════════════════════════════════════════════════════════

#[tokio::test]
async fn assistant_session_only_posts_complex_tasks() {
    use crate::kanban_store::KanbanStore;
    use crate::tool_registry::Tool;
    use crate::tools::kanban_tools::PostTaskTool;
    use sqlx::sqlite::SqliteConnectOptions;
    use sqlx::SqlitePool;
    use std::str::FromStr;
    use std::sync::Arc;

    // ── Setup ──────────────────────────────────────────────────────────
    let pool = Arc::new(
        SqlitePool::connect_with(SqliteConnectOptions::from_str("sqlite::memory:").unwrap())
            .await
            .unwrap(),
    );
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    let store = Arc::new(KanbanStore::new(pool));
    let post_tool = PostTaskTool::new(store.clone());

    // ── Realistic assistant session messages ───────────────────────────
    struct Message {
        text: &'static str,
        expected_strategy: HandlingStrategy,
        /// When PostToBoard, which specialist tags to use.
        tags: Option<&'static [&'static str]>,
    }

    let messages = [
        Message {
            text: "What does the `?` operator do in Rust?",
            expected_strategy: HandlingStrategy::ImmediateResponse,
            tags: None,
        },
        Message {
            text: "What's the latest stable version of Node.js?",
            expected_strategy: HandlingStrategy::InlineTool,
            tags: None,
        },
        Message {
            text: "Can you explain the difference between `Arc` and `Rc`?",
            expected_strategy: HandlingStrategy::ImmediateResponse,
            tags: None,
        },
        Message {
            text: "Check my package.json and list all outdated packages.",
            expected_strategy: HandlingStrategy::InlineTool,
            tags: None,
        },
        Message {
            text: "Implement a complete rate-limiting middleware for our API \
                    that supports per-IP and per-user limits, with Redis as the backend.",
            expected_strategy: HandlingStrategy::PostToBoard,
            tags: Some(&["code", "implementation", "api"]),
        },
        Message {
            text: "How do I use `serde` to deserialize a JSON string in Rust?",
            expected_strategy: HandlingStrategy::ImmediateResponse,
            tags: None,
        },
        Message {
            text: "Set up end-to-end tests for the checkout flow using Playwright.",
            expected_strategy: HandlingStrategy::PostToBoard,
            tags: Some(&["testing", "end-to-end", "frontend"]),
        },
        Message {
            text: "Is there any news about the Rust 2024 edition release?",
            expected_strategy: HandlingStrategy::InlineTool,
            tags: None,
        },
        Message {
            text: "Build me a complete admin dashboard with user management, \
                    analytics charts, and role-based access control.",
            expected_strategy: HandlingStrategy::PostToBoard,
            tags: Some(&["frontend", "fullstack", "implementation"]),
        },
    ];

    let mut posted = 0usize;
    for msg in &messages {
        let decision = detect_task_level(msg.text);

        assert_eq!(
            decision.strategy, msg.expected_strategy,
            "wrong strategy for: {:?}\n  got: {:?} ({})",
            msg.text, decision.strategy, decision.reasoning
        );

        if decision.strategy == HandlingStrategy::PostToBoard {
            let tags = msg.tags.unwrap_or(&["general"]);
            post_tool
                .execute(serde_json::json!({
                    "title": &msg.text[..msg.text.len().min(80)],
                    "description": msg.text,
                    "tags": tags,
                    "complexity_level": decision.complexity_level,
                }))
                .await
                .unwrap();
            posted += 1;
        }
    }

    // Only the three complex requests should have landed on the board.
    let backlog = store.list_backlog_tasks().await.unwrap();
    assert_eq!(
        backlog.len(),
        posted,
        "board should have exactly {posted} task(s)"
    );
    assert!(
        backlog.iter().all(|t| t.complexity_level == 3),
        "every posted task must be complexity level 3"
    );
    assert!(
        backlog.iter().all(|t| t.assigned_agent.is_none()),
        "newly posted tasks must be unassigned (backlog)"
    );
}
