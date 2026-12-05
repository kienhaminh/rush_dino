use std::sync::Arc;

use rushdino_agent::{AgentRuntime, BotTask, BotTaskPriority, BotTaskStatus};
use rushdino_common::{error::RefusalKind, AppError};
use rushdino_space::SpaceLedger;
use sqlx::SqlitePool;

use super::{
    create_thread, delete_thread, list_threads, load_overview, overview_from, update_thread,
    BuildThread, ThreadAuthor, ThreadChange, ThreadState,
};
use crate::spaces::build::{load_session_by_id, BuildSession};

fn thread(id: &str, position: i64) -> BuildThread {
    BuildThread {
        id: id.to_owned(),
        session_id: "s1".to_owned(),
        name: id.to_uppercase(),
        description: String::new(),
        position,
        created_at: "2026-01-01T00:00:00Z".to_owned(),
        updated_at: "2026-01-01T00:00:00Z".to_owned(),
    }
}

fn task(id: &str, position: i64, status: BotTaskStatus, labels: &[&str]) -> BotTask {
    BotTask {
        id: id.to_owned(),
        title: format!("Task {id}"),
        description: String::new(),
        status,
        priority: BotTaskPriority::Medium,
        assigned_agent: Some("build-engineer".to_owned()),
        position,
        last_message_id: None,
        expected_proof: None,
        labels: labels.iter().map(|label| (*label).to_owned()).collect(),
        created_by: "main".to_owned(),
        created_at: "2026-01-01T00:00:00Z".to_owned(),
        updated_at: "2026-01-01T00:00:00Z".to_owned(),
        completed_at: None,
        parent_id: None,
        areas: Vec::new(),
    }
}

const S: &str = "build:s1";

#[test]
fn overview_counts_match_the_mock() {
    use BotTaskStatus::*;
    let threads = [thread("upload", 0), thread("ime", 1), thread("ship", 2)];
    let tasks = [
        task("u1", 0, InProgress, &[S, "build-thread:upload"]),
        task("u2", 1, Done, &[S, "build-thread:upload"]),
        task("u3", 2, Backlog, &[S, "build-thread:upload"]),
        task("i1", 3, Done, &[S, "build-thread:ime"]),
        task("i2", 4, Done, &[S, "build-thread:ime"]),
        task("i3", 5, Review, &[S, "build-thread:ime"]),
        task("p1", 6, Backlog, &[S, "build-thread:ship"]),
        task("o1", 7, Done, &[S]),
        task("o2", 8, Done, &[S]),
        // Another session's card never counts.
        task("x1", 9, InProgress, &["build:s2", "build-thread:upload"]),
    ];
    let overview = overview_from("s1", &threads, &tasks);

    assert_eq!(overview.progress.done, 5);
    assert_eq!(overview.progress.total, 9);
    assert_eq!(overview.progress.review, 1);
    assert_eq!(overview.progress.blocked, 0);
    assert_eq!(overview.progress.threads_open, 3);

    let running: Vec<_> = overview
        .running
        .iter()
        .map(|t| (t.id.as_str(), t.thread_id.as_deref()))
        .collect();
    assert_eq!(running, [("u1", Some("upload")), ("i3", Some("ime"))]);

    let threads: Vec<_> = overview
        .threads
        .iter()
        .map(|t| (t.id.as_str(), t.state, t.done, t.total))
        .collect();
    assert_eq!(
        threads,
        [
            ("upload", ThreadState::Moving, 1, 3),
            ("ime", ThreadState::Moving, 2, 3),
            ("ship", ThreadState::NotStarted, 0, 1),
        ]
    );
    let other = overview.other.clone().expect("tasks outside every thread");
    assert_eq!(
        (other.state, other.done, other.total),
        (ThreadState::Done, 2, 2)
    );

    let json = serde_json::to_value(&overview).unwrap();
    assert_eq!(json["progress"]["threadsOpen"], 3);
    assert_eq!(json["running"][1]["status"], "review");
    assert_eq!(json["running"][1]["assignedAgent"], "build-engineer");
    assert_eq!(json["threads"][2]["state"], "not_started");
}

#[test]
fn thread_labels_resolve_within_the_session_and_by_order() {
    use BotTaskStatus::*;
    // `late` comes first in the list but later in the order.
    let threads = [thread("late", 1), thread("early", 0)];
    let tasks = [
        task(
            "a",
            0,
            Backlog,
            &[S, "build-thread:late", "build-thread:early"],
        ),
        task("b", 1, Backlog, &[S, "build-thread:gone"]),
        task("c", 2, Backlog, &[S, "build-thread:LATE"]),
    ];
    let overview = overview_from("s1", &threads, &tasks);
    let ids: Vec<_> = overview.threads.iter().map(|t| t.id.as_str()).collect();
    assert_eq!(ids, ["early", "late"]);
    assert_eq!(overview.threads[0].tasks.len(), 1, "earlier thread wins");
    assert_eq!(overview.threads[0].tasks[0].id, "a");
    assert_eq!(overview.threads[1].total, 0);
    let other: Vec<_> = overview
        .other
        .unwrap()
        .tasks
        .into_iter()
        .map(|t| t.id)
        .collect();
    assert_eq!(
        other,
        ["b", "c"],
        "unknown or differently cased thread labels fall to Other"
    );
}

#[test]
fn thread_state_follows_its_tasks() {
    use BotTaskStatus::*;
    let threads = [
        thread("blocked", 0),
        thread("partial", 1),
        thread("empty", 2),
        thread("done", 3),
        thread("busy", 4),
    ];
    let tasks = [
        task("b1", 0, Blocked, &[S, "build-thread:blocked"]),
        task("b2", 1, Backlog, &[S, "build-thread:blocked"]),
        task("p1", 2, Done, &[S, "build-thread:partial"]),
        task("p2", 3, Backlog, &[S, "build-thread:partial"]),
        task("d1", 4, Done, &[S, "build-thread:done"]),
        task("x1", 5, Blocked, &[S, "build-thread:busy"]),
        task("x2", 6, InProgress, &[S, "build-thread:busy"]),
    ];
    let overview = overview_from("s1", &threads, &tasks);
    let states: Vec<_> = overview.threads.iter().map(|t| t.state).collect();
    assert_eq!(
        states,
        [
            ThreadState::Blocked,
            ThreadState::Moving,
            ThreadState::NotStarted,
            ThreadState::Done,
            ThreadState::Moving,
        ]
    );
    assert_eq!(overview.progress.threads_open, 4, "an empty thread is open");
    assert_eq!(overview.progress.blocked, 2);
    assert!(overview.other.is_none());
}

struct Fixture {
    _dir: tempfile::TempDir,
    pool: Arc<SqlitePool>,
    runtime: Arc<AgentRuntime>,
}

async fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("data.db");
    let pool = Arc::new(rushdino_common::test_db::file_pool(&db_path).await.unwrap());
    let (pkg, _) =
        rushdino_space::install_package_from_source("builtin:build", &dir.path().join("spaces"))
            .await
            .unwrap();
    let ledger = SpaceLedger::new((*pool).clone(), &db_path, vec![Arc::new(pkg)])
        .await
        .unwrap();
    ledger.install("build").await.unwrap();
    for (id, mission) in [("s1", "m1"), ("s2", "m2")] {
        sqlx::query(
            "INSERT INTO build_sessions (id, title, repo_path, conversation_id, mission_id) \
             VALUES (?1, 'Fix', '/tmp', ?1, ?2)",
        )
        .bind(id)
        .bind(mission)
        .execute(pool.as_ref())
        .await
        .unwrap();
    }
    let runtime = Arc::new(AgentRuntime::new(pool.clone()));
    Fixture {
        _dir: dir,
        pool,
        runtime,
    }
}

async fn session(f: &Fixture, id: &str) -> BuildSession {
    load_session_by_id(&f.pool, &f.runtime, id).await.unwrap()
}

const DINO: ThreadAuthor<'static> = ThreadAuthor {
    actor_id: "main",
    mission_id: Some("m1"),
};

fn refusal(err: AppError) -> (RefusalKind, &'static str) {
    match err {
        AppError::Refused { kind, code, .. } => (kind, code),
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[tokio::test]
async fn only_dino_on_the_session_mission_writes_threads() {
    let f = fixture().await;
    let s1 = session(&f, "s1").await;
    for author in [
        ThreadAuthor {
            actor_id: "build-lead",
            mission_id: Some("m1"),
        },
        ThreadAuthor {
            actor_id: "main",
            mission_id: Some("m2"),
        },
        ThreadAuthor {
            actor_id: "main",
            mission_id: None,
        },
    ] {
        let err = create_thread(&f.pool, &s1, author, "Upload state", "")
            .await
            .unwrap_err();
        assert_eq!(
            refusal(err),
            (RefusalKind::Forbidden, "thread_writer_not_dino")
        );
    }

    let made = create_thread(&f.pool, &s1, DINO, "  Upload state ", "Keep send disabled.")
        .await
        .unwrap();
    assert_eq!(made.name, "Upload state");
    assert_eq!(made.position, 0);

    let lead = ThreadAuthor {
        actor_id: "build-lead",
        mission_id: Some("m1"),
    };
    let rename = ThreadChange {
        name: Some("x".into()),
        ..ThreadChange::default()
    };
    let err = update_thread(&f.pool, &s1, lead, &made.id, rename)
        .await
        .unwrap_err();
    assert_eq!(refusal(err).1, "thread_writer_not_dino");
    let err = delete_thread(&f.pool, &s1, lead, &made.id)
        .await
        .unwrap_err();
    assert_eq!(refusal(err).1, "thread_writer_not_dino");

    // A thread of another session is not found through this one.
    let s2 = session(&f, "s2").await;
    let other_dino = ThreadAuthor {
        actor_id: "main",
        mission_id: Some("m2"),
    };
    let err = delete_thread(&f.pool, &s2, other_dino, &made.id)
        .await
        .unwrap_err();
    assert!(matches!(err, AppError::NotFound(_)), "{err:?}");
}

#[tokio::test]
async fn thread_names_limits_and_order() {
    let f = fixture().await;
    let s1 = session(&f, "s1").await;

    for name in ["", "   ", &"a".repeat(41), "two\nlines"] {
        let err = create_thread(&f.pool, &s1, DINO, name, "")
            .await
            .unwrap_err();
        assert_eq!(refusal(err), (RefusalKind::Invalid, "thread_name_invalid"));
    }
    let err = create_thread(&f.pool, &s1, DINO, "Ok", &"d".repeat(281))
        .await
        .unwrap_err();
    assert_eq!(
        refusal(err),
        (RefusalKind::Invalid, "thread_description_too_long")
    );
    create_thread(&f.pool, &s1, DINO, &"é".repeat(40), &"d".repeat(280))
        .await
        .unwrap();

    for n in 1..12 {
        create_thread(&f.pool, &s1, DINO, &format!("T{n}"), "")
            .await
            .unwrap();
    }
    let err = create_thread(&f.pool, &s1, DINO, "Thirteenth", "")
        .await
        .unwrap_err();
    assert_eq!(refusal(err), (RefusalKind::Conflict, "thread_limit"));

    // Moving the last thread to the front renumbers the rest after it.
    let before = list_threads(&f.pool, "s1").await.unwrap();
    let last = before.last().unwrap().id.clone();
    let moved = update_thread(
        &f.pool,
        &s1,
        DINO,
        &last,
        ThreadChange {
            position: Some(0),
            ..ThreadChange::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(moved.position, 0);
    let after = list_threads(&f.pool, "s1").await.unwrap();
    assert_eq!(after[0].id, last);
    assert_eq!(after[1].id, before[0].id);
    let positions: Vec<_> = after.iter().map(|t| t.position).collect();
    assert_eq!(positions, (0..12).collect::<Vec<_>>());
}

#[tokio::test]
async fn deleting_a_thread_leaves_its_tasks_in_other() {
    let f = fixture().await;
    let s1 = session(&f, "s1").await;
    let made = create_thread(&f.pool, &s1, DINO, "Ship", "").await.unwrap();
    let labels = serde_json::json!(["build:s1", format!("build-thread:{}", made.id)]).to_string();
    sqlx::query(
        "INSERT INTO bot_tasks (id, title, status, labels_json, created_at, updated_at) \
         VALUES ('t1', 'Open the PR', 'in_progress', ?1, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
    )
    .bind(labels)
    .execute(f.pool.as_ref())
    .await
    .unwrap();

    let overview = load_overview(&f.pool, &f.runtime, "s1").await.unwrap();
    assert_eq!(overview.threads[0].total, 1);
    assert_eq!(
        overview.running[0].thread_id.as_deref(),
        Some(made.id.as_str())
    );

    delete_thread(&f.pool, &s1, DINO, &made.id).await.unwrap();
    let overview = load_overview(&f.pool, &f.runtime, "s1").await.unwrap();
    assert!(overview.threads.is_empty());
    assert_eq!(overview.other.unwrap().total, 1);
    assert_eq!(overview.running[0].thread_id, None);

    let err = load_overview(&f.pool, &f.runtime, "nope")
        .await
        .unwrap_err();
    assert!(matches!(err, AppError::NotFound(_)), "{err:?}");
}
