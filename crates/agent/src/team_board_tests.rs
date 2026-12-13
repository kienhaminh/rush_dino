use super::*;
use crate::bot_tasks::{CreateBotTaskInput, UpdateBotTaskInput};

struct Fixture {
    _dir: tempfile::TempDir,
    pool: Arc<SqlitePool>,
    tasks: BotTaskStore,
    messages: AgentMessageStore,
}

async fn fixture(bots: &[(&str, Option<&str>)]) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let pool = Arc::new(
        rushdino_common::test_db::file_pool(&dir.path().join("data.db"))
            .await
            .unwrap(),
    );
    for (id, to) in bots {
        sqlx::query(
            "INSERT INTO bots (id, reports_to) VALUES (?1, ?2) \
             ON CONFLICT(id) DO UPDATE SET reports_to = excluded.reports_to",
        )
        .bind(id)
        .bind(to)
        .execute(pool.as_ref())
        .await
        .unwrap();
    }
    Fixture {
        tasks: BotTaskStore::new(pool.clone()),
        messages: AgentMessageStore::new(pool.clone()),
        pool,
        _dir: dir,
    }
}

impl Fixture {
    async fn task(&self, title: &str, agent: &str, priority: &str, areas: &[&str]) -> BotTask {
        self.tasks
            .create(CreateBotTaskInput {
                title: title.to_owned(),
                assigned_agent: Some(agent.to_owned()),
                priority: Some(priority.to_owned()),
                areas: areas.iter().map(|a| (*a).to_owned()).collect(),
                created_by: Some("pm".to_owned()),
                ..CreateBotTaskInput::default()
            })
            .await
            .unwrap()
    }

    /// Hands `task` to its bot the way `dispatch` does and returns the inbox message.
    async fn dispatch(&self, task: &BotTask, from: &str) -> AgentMessage {
        let agent = task.assigned_agent.clone().unwrap();
        let msg = self
            .messages
            .send_structured(SendMessageOptions {
                from: from.to_owned(),
                to: agent.clone(),
                content: task_brief(task),
                state: AgentMessageState::Pending,
                kind: Some("request".to_owned()),
                ..Default::default()
            })
            .await
            .unwrap();
        self.tasks
            .mark_dispatched(&task.id, &agent, &msg.id)
            .await
            .unwrap();
        msg
    }

    async fn mark(&self, task: &BotTask, status: &str) {
        self.tasks
            .update(
                &task.id,
                UpdateBotTaskInput {
                    status: Some(status.to_owned()),
                    ..UpdateBotTaskInput::default()
                },
            )
            .await
            .unwrap();
    }
}

const TEAM: &[(&str, Option<&str>)] = &[
    ("main", None),
    ("pm", None),
    ("dev", Some("pm")),
    ("qa", Some("pm")),
    ("writer", None),
];

#[tokio::test]
async fn done_task_hands_the_bot_its_most_urgent_backlog_task() {
    let f = fixture(TEAM).await;
    let first = f.task("Build login", "dev", "medium", &[]).await;
    let _low = f.task("Polish copy", "dev", "low", &[]).await;
    let urgent = f.task("Fix crash", "dev", "urgent", &[]).await;
    let msg = f.dispatch(&first, "pm").await;
    f.mark(&first, "done").await;

    let after = settle_and_pull(f.pool.clone(), &f.messages, "dev", &msg)
        .await
        .unwrap();
    let AfterTurn::Pulled { next, message_id } = after else {
        panic!("expected a pull, got {after:?}");
    };
    assert_eq!(next.id, urgent.id);
    assert_eq!(next.status, BotTaskStatus::InProgress);
    let inbox = f.messages.inbox("dev", true).await.unwrap();
    let handed = inbox.iter().find(|m| m.id == message_id).unwrap();
    assert_eq!(
        handed.from_agent, "pm",
        "the next task comes from the bot's manager"
    );
    assert!(handed.content.contains(&urgent.id));
    assert!(handed.content.contains("`complete`"));
    assert_eq!(
        HierarchyStore::new(f.pool.clone())
            .autopull_streak("dev")
            .await
            .unwrap(),
        1
    );
}

#[tokio::test]
async fn unmarked_task_goes_to_review_and_nothing_is_pulled() {
    let f = fixture(TEAM).await;
    let first = f.task("Build login", "dev", "medium", &[]).await;
    f.task("Next thing", "dev", "medium", &[]).await;
    let msg = f.dispatch(&first, "pm").await;

    let after = settle_and_pull(f.pool.clone(), &f.messages, "dev", &msg)
        .await
        .unwrap();
    assert!(matches!(
        after,
        AfterTurn::Settled(TurnTaskOutcome::Unmarked(_))
    ));
    assert_eq!(
        f.tasks.get(&first.id).await.unwrap().unwrap().status,
        BotTaskStatus::Review
    );
    assert!(f.tasks.notes(&first.id).await.unwrap()[0]
        .body
        .contains("without marking"));
    assert_eq!(f.tasks.in_progress_count("dev").await.unwrap(), 0);
}

#[tokio::test]
async fn blocked_paused_or_long_streak_stops_the_pull() {
    let f = fixture(TEAM).await;
    let hierarchy = HierarchyStore::new(f.pool.clone());

    let a = f.task("A", "dev", "medium", &[]).await;
    f.task("B", "dev", "medium", &[]).await;
    let msg = f.dispatch(&a, "pm").await;
    f.mark(&a, "blocked").await;
    let after = settle_and_pull(f.pool.clone(), &f.messages, "dev", &msg)
        .await
        .unwrap();
    assert!(matches!(
        after,
        AfterTurn::Settled(TurnTaskOutcome::Stopped(_))
    ));

    let c = f.task("C", "qa", "medium", &[]).await;
    f.task("D", "qa", "medium", &[]).await;
    hierarchy.set_autopull_paused("qa", true).await.unwrap();
    let msg = f.dispatch(&c, "pm").await;
    f.mark(&c, "done").await;
    let after = settle_and_pull(f.pool.clone(), &f.messages, "qa", &msg)
        .await
        .unwrap();
    assert!(matches!(
        after,
        AfterTurn::Settled(TurnTaskOutcome::Done(_))
    ));

    let e = f.task("E", "writer", "medium", &[]).await;
    let next = f.task("F", "writer", "medium", &[]).await;
    for _ in 0..MAX_AUTOPULL_STREAK {
        hierarchy.bump_autopull_streak("writer").await.unwrap();
    }
    let msg = f.dispatch(&e, "main").await;
    f.mark(&e, "done").await;
    let after = settle_and_pull(f.pool.clone(), &f.messages, "writer", &msg)
        .await
        .unwrap();
    assert!(matches!(after, AfterTurn::Settled(_)));
    let notes = f.tasks.notes(&next.id).await.unwrap();
    assert!(notes[0].body.starts_with("Auto-pull paused"));
}

#[tokio::test]
async fn only_the_assigned_turn_reads_its_manager_notes() {
    let f = fixture(TEAM).await;
    let mine = f
        .task("Build login", "dev", "medium", &["desktop/auth"])
        .await;
    let msg = f.dispatch(&mine, "pm").await;
    f.task("Write tests", "dev", "high", &[]).await;
    let theirs = f.task("Release notes", "writer", "medium", &[]).await;
    f.mark(&theirs, "in_progress").await;
    f.tasks
        .add_note(&mine.id, "pm", "Use the new token API")
        .await
        .unwrap();
    f.tasks
        .add_note(&mine.id, "dev", "my own progress note")
        .await
        .unwrap();

    assert!(board_context(f.pool.clone(), "dev", "unrelated")
        .await
        .unwrap()
        .is_none());
    let ctx = board_context(f.pool.clone(), "dev", &msg.id)
        .await
        .unwrap()
        .unwrap();
    assert!(ctx.contains("You report to pm."));
    assert!(
        !ctx.contains(&format!("(task {})", mine.id)),
        "the task brief already names this turn's task and says to mark it complete"
    );
    assert!(ctx.contains("pm: Use the new token API"));
    assert!(!ctx.contains("my own progress note"));
    assert!(!ctx.contains("Write tests"));
    assert!(!ctx.contains("Release notes"));
    let team = team_now_lines(&f.tasks, &f.messages).await.unwrap();
    assert!(team.iter().any(|line| line.contains("Release notes")));
    assert!(
        !ctx.contains("- dev: in progress"),
        "own work is not listed as team work"
    );

    let again = board_context(f.pool.clone(), "dev", &msg.id)
        .await
        .unwrap()
        .unwrap();
    assert!(
        !again.contains("Use the new token API"),
        "a note is shown once"
    );
}

#[tokio::test]
async fn overlapping_work_is_flagged_once_to_both_bots_and_their_manager() {
    let f = fixture(TEAM).await;
    let qa = f
        .task("Login flow checks", "qa", "medium", &["desktop/auth"])
        .await;
    f.mark(&qa, "in_progress").await;
    let dev = f
        .task("Rework login", "dev", "medium", &["desktop/auth/token"])
        .await;
    f.mark(&dev, "in_progress").await;
    let unrelated = f
        .task("Music player", "writer", "medium", &["desktop/music"])
        .await;
    f.mark(&unrelated, "in_progress").await;

    let dev = f.tasks.get(&dev.id).await.unwrap().unwrap();
    let found = flag_overlaps(f.pool.clone(), &f.messages, &dev)
        .await
        .unwrap();
    assert_eq!(
        found.iter().map(|t| t.id.clone()).collect::<Vec<_>>(),
        vec![qa.id.clone()]
    );
    assert!(f.tasks.notes(&dev.id).await.unwrap()[0].body.contains("qa"));
    assert!(f.tasks.notes(&qa.id).await.unwrap()[0].body.contains("dev"));
    let pm_inbox = f.messages.inbox("pm", true).await.unwrap();
    assert_eq!(pm_inbox.len(), 1);
    assert!(pm_inbox[0].content.contains("Possible overlap"));

    flag_overlaps(f.pool.clone(), &f.messages, &dev)
        .await
        .unwrap();
    assert_eq!(
        f.messages.inbox("pm", true).await.unwrap().len(),
        1,
        "flagged once"
    );
    assert_eq!(f.tasks.notes(&qa.id).await.unwrap().len(), 1);
}

#[test]
fn similar_titles_overlap_without_areas() {
    let task = |title: &str| BotTask {
        id: title.to_owned(),
        title: title.to_owned(),
        description: String::new(),
        status: BotTaskStatus::InProgress,
        priority: Default::default(),
        assigned_agent: Some("x".to_owned()),
        position: 0,
        last_message_id: None,
        expected_proof: None,
        labels: Vec::new(),
        created_by: "main".to_owned(),
        created_at: String::new(),
        updated_at: String::new(),
        completed_at: None,
        parent_id: None,
        areas: Vec::new(),
    };
    assert!(crate::bot_tasks::tasks_overlap(
        &task("Refactor inbox dispatcher retries"),
        &task("Inbox dispatcher retries cleanup")
    ));
    assert!(!crate::bot_tasks::tasks_overlap(
        &task("Refactor inbox dispatcher"),
        &task("Design avatar morphs")
    ));
}

#[test]
fn paths_match_work_areas_by_whole_segments() {
    assert!(path_in_area(
        "/home/u/repo/crates/desktop/src/main.rs",
        "crates/desktop"
    ));
    assert!(path_in_area(
        "crates/desktop/src/main.rs",
        "/crates/desktop/"
    ));
    assert!(path_in_area("src/auth/token.rs", "src/auth"));
    assert!(!path_in_area("crates/desktop-extra/a.rs", "crates/desktop"));
    assert!(!path_in_area("a/b.rs", "a"), "too short to mean a folder");
}

#[tokio::test]
async fn writing_in_another_bots_area_warns_without_blocking() {
    let f = fixture(TEAM).await;
    let qa = f.task("Auth checks", "qa", "medium", &["src/auth"]).await;
    f.mark(&qa, "in_progress").await;
    let warning = area_warning(f.pool.clone(), "dev", "/ws/src/auth/token.rs")
        .await
        .unwrap();
    assert!(warning.contains("qa is working on \"Auth checks\""));
    assert!(area_warning(f.pool.clone(), "qa", "/ws/src/auth/token.rs")
        .await
        .is_none());
    assert!(area_warning(f.pool.clone(), "dev", "/ws/src/ui/app.rs")
        .await
        .is_none());
}

#[tokio::test]
async fn handoff_keeps_the_operator_chat_and_root_run() {
    let f = fixture(TEAM).await;
    let mut items = Vec::new();
    for title in ["Finished", "Next"] {
        items.push(
            f.tasks
                .create(CreateBotTaskInput {
                    title: title.into(),
                    assigned_agent: Some("dev".into()),
                    ..Default::default()
                })
                .await
                .unwrap(),
        );
    }
    let mut message = f.dispatch(&items[0], "pm").await;
    message.root_chat_conversation_id = Some("chat-a".into());
    message.root_run_id = Some("run-a".into());
    message.mission_id = Some("mission-a".into());
    f.mark(&items[0], "done").await;
    let AfterTurn::Pulled { next, message_id } =
        settle_and_pull(f.pool.clone(), &f.messages, "dev", &message)
            .await
            .unwrap()
    else {
        panic!("the next backlog task should be dispatched");
    };
    assert_eq!(next.id, items[1].id);
    let sent = f.messages.get(&message_id).await.unwrap().unwrap();
    assert_eq!(sent.mission_id, message.mission_id);
    assert_eq!(
        sent.root_chat_conversation_id,
        message.root_chat_conversation_id
    );
    assert_eq!(sent.root_run_id, message.root_run_id);
}
