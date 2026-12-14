use std::sync::Arc;

use sqlx::SqlitePool;

use super::*;
use crate::{
    agent_message_store::{AgentMessage, AgentMessageState, AgentMessageStore},
    bot_tasks::{BotTaskStatus, BotTaskStore, UpdateBotTaskInput},
};

struct Fixture {
    _dir: tempfile::TempDir,
    pool: Arc<SqlitePool>,
    main_id: String,
    rooms: Rooms,
    messages: Arc<AgentMessageStore>,
    board: BotTaskStore,
}

/// Bots `(id, reports_to)`; every bot has its inbox on.
async fn fixture(bots: &[(&str, Option<&str>)]) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let pool = Arc::new(
        rushdino_common::test_db::file_pool(&dir.path().join("data.db"))
            .await
            .unwrap(),
    );
    let main_id: String = sqlx::query_scalar("SELECT id FROM bots WHERE is_main = 1")
        .fetch_one(pool.as_ref())
        .await
        .unwrap();
    for (id, to) in bots {
        sqlx::query("INSERT INTO bots (id, reports_to, slug) VALUES (?1, ?2, ?3)")
            .bind(id)
            .bind(to)
            .bind(match *id {
                "00000000-0000-4000-8000-000000000001" => "dev",
                "00000000-0000-4000-8000-000000000002" => "qa",
                "00000000-0000-4000-8000-000000000003" => "pm",
                "00000000-0000-4000-8000-000000000005" => "lead",
                _ => *id,
            })
            .execute(pool.as_ref())
            .await
            .unwrap();
    }
    let messages = Arc::new(AgentMessageStore::new(pool.clone()));
    Fixture {
        rooms: Rooms::new(messages.clone()),
        board: BotTaskStore::new(pool.clone()),
        messages,
        pool,
        main_id,
        _dir: dir,
    }
}

fn team() -> Vec<(&'static str, Option<&'static str>)> {
    vec![
        ("00000000-0000-4000-8000-000000000001", None),
        ("00000000-0000-4000-8000-000000000002", None),
        ("00000000-0000-4000-8000-000000000003", None),
    ]
}

fn open_req(lead: &str, members: &[&str]) -> OpenRoom {
    OpenRoom {
        lead: lead.to_owned(),
        requester: "operator".to_owned(),
        title: "Price page".to_owned(),
        brief: "Build the price page with three plans.".to_owned(),
        done_criteria: "The page renders and its test passes.".to_owned(),
        members: members.iter().map(|m| (*m).to_owned()).collect(),
        discuss: true,
        provenance: Provenance {
            root_chat_conversation_id: Some("desktop".to_owned()),
            ..Provenance::default()
        },
        ..OpenRoom::default()
    }
}

fn task(key: &str, title: &str, assignee: &str, deps: &[&str]) -> PlanTask {
    PlanTask {
        key: Some(key.to_owned()),
        title: title.to_owned(),
        assignee: assignee.to_owned(),
        depends_on: deps.iter().map(|d| (*d).to_owned()).collect(),
        ..PlanTask::default()
    }
}

impl Fixture {
    /// Room wakes waiting for `bot`, oldest first.
    async fn wakes(&self, bot: &str) -> Vec<AgentMessage> {
        let mut out: Vec<AgentMessage> = self
            .messages
            .inbox(bot, false)
            .await
            .unwrap()
            .into_iter()
            .filter(|m| m.from_agent == ROOM_SENDER && m.state == AgentMessageState::Pending)
            .collect();
        out.sort_by(|a, b| a.created_at.cmp(&b.created_at));
        out
    }

    async fn only_wake(&self, bot: &str) -> AgentMessage {
        let wakes = self.wakes(bot).await;
        assert_eq!(wakes.len(), 1, "{bot} should have one room wake: {wakes:?}");
        wakes.into_iter().next().unwrap()
    }

    /// Runs a room wake's turn to its end with `text` as the bot's final answer.
    async fn turn(&self, message: &AgentMessage, text: &str) {
        self.rooms
            .after_turn(message, &message.to_agent, text)
            .await
            .unwrap();
        self.messages.mark_processed(&message.id).await.unwrap();
    }

    async fn room(&self, id: &str) -> RoomView {
        self.rooms.view(id).await.unwrap().unwrap()
    }

    async fn set_status(&self, task_id: &str, status: &str) {
        self.board
            .update(
                task_id,
                UpdateBotTaskInput {
                    status: Some(status.to_owned()),
                    ..UpdateBotTaskInput::default()
                },
            )
            .await
            .unwrap();
    }
}

fn task_by_key<'a>(view: &'a RoomView, key: &str) -> &'a RoomTask {
    view.tasks.iter().find(|t| t.key == key).unwrap()
}

#[tokio::test]
async fn a_room_runs_from_brief_to_one_answer() {
    let f = fixture(&team()).await;
    let view = f
        .rooms
        .open(open_req(
            "main",
            &[
                "00000000-0000-4000-8000-000000000001",
                "00000000-0000-4000-8000-000000000002",
            ],
        ))
        .await
        .unwrap();
    let room = view.room.id.clone();
    assert_eq!(view.room.phase, Phase::Analyze);
    assert_eq!(view.posts[0].kind, PostKind::Brief);

    // Each member analyses alone: a later analysis turn never shows an earlier one.
    let dev = f.only_wake("00000000-0000-4000-8000-000000000001").await;
    let qa = f.only_wake("00000000-0000-4000-8000-000000000002").await;
    f.turn(&dev, "DEV-ANALYSIS: split UI and data.").await;
    let qa_input = turn_input(&f.pool, &qa.id).await.unwrap().unwrap();
    assert!(qa_input.contains("your own analysis"), "{qa_input}");
    assert!(!qa_input.contains("DEV-ANALYSIS"), "{qa_input}");
    assert_eq!(f.room(&room).await.room.phase, Phase::Analyze);
    f.turn(&qa, "QA-ANALYSIS: test first.").await;

    // Then they critique each other, seeing every analysis.
    let view = f.room(&room).await;
    assert_eq!((view.room.phase, view.room.round), (Phase::Debate, 1));
    let dev = f.only_wake("00000000-0000-4000-8000-000000000001").await;
    let input = turn_input(&f.pool, &dev.id).await.unwrap().unwrap();
    assert!(
        input.contains("DEV-ANALYSIS") && input.contains("QA-ANALYSIS"),
        "{input}"
    );
    f.turn(&dev, "Agree with QA.").await;
    f.turn(
        &f.only_wake("00000000-0000-4000-8000-000000000002").await,
        "Data first.",
    )
    .await;

    // The lead decides; only the task that waits for nothing starts.
    let view = f.room(&room).await;
    assert_eq!(view.room.phase, Phase::Decide);
    let decide = f.only_wake(&f.main_id).await;
    let view = f
        .rooms
        .decide(
            &room,
            "main",
            Plan {
                decision: "Data first, then the page.".to_owned(),
                tasks: vec![
                    task(
                        "data",
                        "Price data",
                        "00000000-0000-4000-8000-000000000001",
                        &[],
                    ),
                    task(
                        "page",
                        "Price page",
                        "00000000-0000-4000-8000-000000000002",
                        &["data"],
                    ),
                ],
            },
        )
        .await
        .unwrap();
    f.turn(&decide, "").await;
    assert_eq!(view.room.phase, Phase::Work);
    let data = task_by_key(&view, "data").clone();
    let page = task_by_key(&view, "page").clone();
    assert_eq!(data.task.status, BotTaskStatus::InProgress);
    assert_eq!(page.task.status, BotTaskStatus::Backlog);
    assert_eq!(page.depends_on, vec![data.task.id.clone()]);
    // Reviewers are picked from the room, never the assignee.
    assert_eq!(
        data.reviewer.as_deref(),
        Some("00000000-0000-4000-8000-000000000002")
    );
    assert_eq!(
        page.reviewer.as_deref(),
        Some("00000000-0000-4000-8000-000000000001")
    );

    // Done work goes to its reviewer before the next task starts.
    let work = f.only_wake("00000000-0000-4000-8000-000000000001").await;
    let input = turn_input(&f.pool, &work.id).await.unwrap().unwrap();
    assert!(
        input.contains("Price data") && input.contains("Data first"),
        "{input}"
    );
    f.set_status(&data.task.id, "done").await;
    f.turn(&work, "Data ready in prices.json.").await;
    let view = f.room(&room).await;
    assert_eq!(
        task_by_key(&view, "data").task.status,
        BotTaskStatus::Review
    );
    assert_eq!(
        task_by_key(&view, "page").task.status,
        BotTaskStatus::Backlog
    );
    let review = f.only_wake("00000000-0000-4000-8000-000000000002").await;
    f.rooms
        .review(
            "00000000-0000-4000-8000-000000000002",
            &data.task.id,
            true,
            "prices.json has three plans",
        )
        .await
        .unwrap();
    f.turn(&review, "Passed.").await;

    // The page task starts with the data task's result in its input.
    let view = f.room(&room).await;
    assert_eq!(task_by_key(&view, "data").task.status, BotTaskStatus::Done);
    let work = f.only_wake("00000000-0000-4000-8000-000000000002").await;
    let input = turn_input(&f.pool, &work.id).await.unwrap().unwrap();
    assert!(input.contains("Data ready in prices.json."), "{input}");
    f.set_status(&page.task.id, "done").await;
    f.turn(&work, "Page done.").await;
    let review = f.only_wake("00000000-0000-4000-8000-000000000001").await;
    f.rooms
        .review(
            "00000000-0000-4000-8000-000000000001",
            &page.task.id,
            true,
            "renders",
        )
        .await
        .unwrap();
    f.turn(&review, "ok").await;

    // The lead gives the one answer, which closes the room.
    assert_eq!(f.room(&room).await.room.phase, Phase::Deliver);
    let deliver = f.only_wake(&f.main_id).await;
    let input = turn_input(&f.pool, &deliver.id).await.unwrap().unwrap();
    assert!(
        input.contains("Page done.") && input.contains("done criteria"),
        "{input}"
    );
    f.turn(&deliver, "The price page is live.").await;
    let view = f.room(&room).await;
    assert_eq!(
        (view.room.phase, view.room.outcome),
        (Phase::Closed, Outcome::Delivered)
    );
    assert_eq!(view.posts.last().unwrap().kind, PostKind::Answer);
}

#[tokio::test]
async fn a_failed_review_sends_the_task_back_then_asks_the_lead() {
    let f = fixture(&team()).await;
    let mut req = open_req(
        "main",
        &[
            "00000000-0000-4000-8000-000000000001",
            "00000000-0000-4000-8000-000000000002",
        ],
    );
    req.discuss = false;
    req.plan = Some(Plan {
        decision: "One task.".to_owned(),
        tasks: vec![PlanTask {
            reviewer: Some("00000000-0000-4000-8000-000000000002".to_owned()),
            ..task("t1", "Build", "00000000-0000-4000-8000-000000000001", &[])
        }],
    });
    let view = f.rooms.open(req).await.unwrap();
    let room = view.room.id.clone();
    let id = view.tasks[0].task.id.clone();

    for round in 1..=MAX_REWORK + 1 {
        let work = f.only_wake("00000000-0000-4000-8000-000000000001").await;
        if round > 1 {
            let input = turn_input(&f.pool, &work.id).await.unwrap().unwrap();
            assert!(input.contains("missing test"), "{input}");
        }
        f.set_status(&id, "done").await;
        f.turn(&work, "built").await;
        let review = f.only_wake("00000000-0000-4000-8000-000000000002").await;
        f.rooms
            .review(
                "00000000-0000-4000-8000-000000000002",
                &id,
                false,
                "missing test",
            )
            .await
            .unwrap();
        f.turn(&review, "failed").await;
    }
    let view = f.room(&room).await;
    assert_eq!(view.tasks[0].task.status, BotTaskStatus::Blocked);
    assert!(f
        .wakes("00000000-0000-4000-8000-000000000001")
        .await
        .is_empty());
    let replan = f.only_wake(&f.main_id).await;
    let input = turn_input(&f.pool, &replan.id).await.unwrap().unwrap();
    assert!(
        input.contains("unblock") && input.contains("missing test"),
        "{input}"
    );
}

#[tokio::test]
async fn a_bad_plan_writes_nothing() {
    let f = fixture(&team()).await;
    let cases = [
        vec![
            task("a", "A", "00000000-0000-4000-8000-000000000001", &["b"]),
            task("b", "B", "00000000-0000-4000-8000-000000000002", &["a"]),
        ],
        vec![task(
            "a",
            "A",
            "00000000-0000-4000-8000-000000000001",
            &["nope"],
        )],
        vec![task("a", "A", "main", &[])],
        vec![task("a", "A", "ghost", &[])],
        vec![
            task("a", "A", "00000000-0000-4000-8000-000000000001", &[]),
            task("a", "B", "00000000-0000-4000-8000-000000000002", &[]),
        ],
    ];
    for tasks in cases {
        let mut req = open_req("main", &["00000000-0000-4000-8000-000000000001"]);
        req.discuss = false;
        req.plan = Some(Plan {
            decision: "x".to_owned(),
            tasks,
        });
        assert!(f.rooms.open(req).await.is_err());
    }
    let rooms: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM team_rooms")
        .fetch_one(f.pool.as_ref())
        .await
        .unwrap();
    let tasks: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM bot_tasks")
        .fetch_one(f.pool.as_ref())
        .await
        .unwrap();
    assert_eq!((rooms, tasks), (0, 0));
}

#[tokio::test]
async fn only_the_lead_decides_and_a_peer_lead_stays_in_its_branch() {
    let f = fixture(&[
        ("00000000-0000-4000-8000-000000000005", None),
        (
            "00000000-0000-4000-8000-000000000001",
            Some("00000000-0000-4000-8000-000000000005"),
        ),
        ("00000000-0000-4000-8000-000000000002", None),
        ("00000000-0000-4000-8000-000000000003", None),
    ])
    .await;
    let view = f
        .rooms
        .open(open_req(
            "00000000-0000-4000-8000-000000000005",
            &["00000000-0000-4000-8000-000000000001"],
        ))
        .await
        .unwrap();
    let room = view.room.id.clone();
    let plan = |assignee: &str| Plan {
        decision: "x".to_owned(),
        tasks: vec![task("t1", "Work", assignee, &[])],
    };
    assert!(f
        .rooms
        .decide(
            &room,
            "00000000-0000-4000-8000-000000000001",
            plan("00000000-0000-4000-8000-000000000001")
        )
        .await
        .is_err());
    // qa is neither in the room nor under the lead.
    assert!(f
        .rooms
        .decide(
            &room,
            "00000000-0000-4000-8000-000000000005",
            plan("00000000-0000-4000-8000-000000000002")
        )
        .await
        .is_err());
    let view = f
        .rooms
        .decide(
            &room,
            "00000000-0000-4000-8000-000000000005",
            plan("00000000-0000-4000-8000-000000000001"),
        )
        .await
        .unwrap();
    assert_eq!(view.room.phase, Phase::Work);
    // Deciding early stops the analyses still waiting.
    assert!(f
        .wakes("00000000-0000-4000-8000-000000000001")
        .await
        .iter()
        .all(|w| { !w.content.contains("analysis") }));
}

#[tokio::test]
async fn slow_members_are_left_behind_after_the_timeout() {
    let f = fixture(&team()).await;
    let view = f
        .rooms
        .open(open_req(
            "main",
            &[
                "00000000-0000-4000-8000-000000000001",
                "00000000-0000-4000-8000-000000000002",
            ],
        ))
        .await
        .unwrap();
    let room = view.room.id.clone();
    f.turn(
        &f.only_wake("00000000-0000-4000-8000-000000000001").await,
        "dev view",
    )
    .await;
    sqlx::query("UPDATE team_rooms SET phase_started_at = ?2 WHERE id = ?1")
        .bind(&room)
        .bind(
            (chrono::Utc::now() - chrono::Duration::minutes(BARRIER_TIMEOUT_MINUTES + 1))
                .to_rfc3339(),
        )
        .execute(f.pool.as_ref())
        .await
        .unwrap();
    f.rooms.tick().await.unwrap();
    let view = f.room(&room).await;
    // One analysis is no debate: the lead decides.
    assert_eq!(view.room.phase, Phase::Decide);
    assert!(f
        .wakes("00000000-0000-4000-8000-000000000002")
        .await
        .is_empty());
    assert!(view.posts.iter().any(|p| p.kind == PostKind::Note
        && p.body
            .contains("without 00000000-0000-4000-8000-000000000002")));
}

#[tokio::test]
async fn a_failed_member_turn_is_noted_and_the_room_goes_on() {
    let f = fixture(&team()).await;
    let view = f
        .rooms
        .open(open_req(
            "main",
            &[
                "00000000-0000-4000-8000-000000000001",
                "00000000-0000-4000-8000-000000000002",
            ],
        ))
        .await
        .unwrap();
    let room = view.room.id.clone();
    f.turn(
        &f.only_wake("00000000-0000-4000-8000-000000000001").await,
        "dev view",
    )
    .await;
    let qa = f.only_wake("00000000-0000-4000-8000-000000000002").await;
    f.messages
        .mark_failed(&qa.id, "provider down")
        .await
        .unwrap();
    f.rooms.tick().await.unwrap();
    let view = f.room(&room).await;
    assert_eq!(view.room.phase, Phase::Decide);
    assert!(view.posts.iter().any(|p| p.body.contains("provider down")));
}

#[tokio::test]
async fn a_lead_that_never_decides_gets_one_reminder_then_answers() {
    let f = fixture(&team()).await;
    let view = f
        .rooms
        .open(open_req("main", &["00000000-0000-4000-8000-000000000001"]))
        .await
        .unwrap();
    let room = view.room.id.clone();
    f.turn(
        &f.only_wake("00000000-0000-4000-8000-000000000001").await,
        "dev view",
    )
    .await;
    f.turn(&f.only_wake(&f.main_id).await, "hmm").await;
    let again = f.only_wake(&f.main_id).await;
    let input = turn_input(&f.pool, &again.id).await.unwrap().unwrap();
    assert!(input.contains("ended without a decision"), "{input}");
    f.turn(&again, "No work needed: answer directly.").await;
    let view = f.room(&room).await;
    assert_eq!(view.room.phase, Phase::Deliver);
    assert_eq!(
        view.room.decision.as_deref(),
        Some("No work needed: answer directly.")
    );
}

#[tokio::test]
async fn a_peer_lead_answers_whoever_asked() {
    let f = fixture(&[
        ("00000000-0000-4000-8000-000000000005", None),
        (
            "00000000-0000-4000-8000-000000000001",
            Some("00000000-0000-4000-8000-000000000005"),
        ),
    ])
    .await;
    let mut req = open_req(
        "00000000-0000-4000-8000-000000000005",
        &["00000000-0000-4000-8000-000000000001"],
    );
    req.requester = "main".to_owned();
    req.discuss = false;
    req.plan = Some(Plan {
        decision: "Nothing to build.".to_owned(),
        tasks: Vec::new(),
    });
    let view = f.rooms.open(req).await.unwrap();
    assert_eq!(view.room.phase, Phase::Deliver);
    f.turn(
        &f.only_wake("00000000-0000-4000-8000-000000000005").await,
        "Answer for main.",
    )
    .await;
    let to_main = f.messages.inbox(&f.main_id, false).await.unwrap();
    let answer = to_main
        .iter()
        .find(|m| m.from_agent == "00000000-0000-4000-8000-000000000005")
        .expect("the answer goes to main");
    assert_eq!(answer.kind, "deliverable");
    assert_eq!(answer.state, AgentMessageState::Pending);
    assert_eq!(answer.content, "Answer for main.");
}

#[tokio::test]
async fn room_tasks_never_start_from_the_bots_own_board() {
    let f = fixture(&team()).await;
    let mut req = open_req("main", &["00000000-0000-4000-8000-000000000001"]);
    req.discuss = false;
    req.plan = Some(Plan {
        decision: "Two steps.".to_owned(),
        tasks: vec![
            task("a", "A", "00000000-0000-4000-8000-000000000001", &[]),
            task("b", "B", "00000000-0000-4000-8000-000000000001", &["a"]),
        ],
    });
    f.rooms.open(req).await.unwrap();
    assert!(f
        .board
        .next_backlog_for("00000000-0000-4000-8000-000000000001")
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn closing_takes_unstarted_tasks_off_the_board() {
    let f = fixture(&team()).await;
    let mut req = open_req("main", &["00000000-0000-4000-8000-000000000001"]);
    req.discuss = false;
    req.plan = Some(Plan {
        decision: "Two steps.".to_owned(),
        tasks: vec![
            task("a", "A", "00000000-0000-4000-8000-000000000001", &[]),
            task("b", "B", "00000000-0000-4000-8000-000000000001", &["a"]),
        ],
    });
    let view = f.rooms.open(req).await.unwrap();
    let room = view.room.id.clone();
    let view = f.rooms.close(&room, "main", "not needed").await.unwrap();
    assert_eq!(view.room.outcome, Outcome::Cancelled);
    // The started task stays (its bot is on it); the one that never started is gone.
    assert_eq!(view.tasks.len(), 1);
    assert_eq!(view.tasks[0].key, "a");
    assert!(f
        .wakes("00000000-0000-4000-8000-000000000001")
        .await
        .is_empty());
}

#[tokio::test]
async fn room_resolves_slugs_to_uuid_before_persisting() {
    let f = fixture(&team()).await;
    let view = f.rooms.open(open_req("main", &["dev"])).await.unwrap();
    assert_eq!(view.room.lead, f.main_id);
    assert!(view
        .members
        .iter()
        .any(|member| member.bot_id == "00000000-0000-4000-8000-000000000001"));
    assert_eq!(
        f.wakes("00000000-0000-4000-8000-000000000001").await.len(),
        1
    );
}
