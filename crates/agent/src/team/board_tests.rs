use super::*;
use crate::bot_tasks::{CreateBotTaskInput, UpdateBotTaskInput};

struct Fixture {
    _dir: tempfile::TempDir,
    pool: Arc<SqlitePool>,
    main_id: String,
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
    let main_id: String = sqlx::query_scalar("SELECT id FROM bots WHERE is_main = 1")
        .fetch_one(pool.as_ref())
        .await
        .unwrap();
    for (id, to) in bots {
        sqlx::query(
            "INSERT INTO bots (id, reports_to, slug) VALUES (?1, ?2, ?3) \
             ON CONFLICT(id) DO UPDATE SET reports_to = excluded.reports_to",
        )
        .bind(id)
        .bind(to)
        .bind(id)
        .execute(pool.as_ref())
        .await
        .unwrap();
    }
    Fixture {
        tasks: BotTaskStore::new(pool.clone()),
        messages: AgentMessageStore::new(pool.clone()),
        pool,
        main_id,
        _dir: dir,
    }
}

impl Fixture {
    async fn task(&self, title: &str, agent: &str, priority: &str, areas: &[&str]) -> BotTask {
        self.task_by(
            "00000000-0000-4000-8000-000000000003",
            title,
            agent,
            priority,
            areas,
        )
        .await
    }

    async fn task_by(
        &self,
        creator: &str,
        title: &str,
        agent: &str,
        priority: &str,
        areas: &[&str],
    ) -> BotTask {
        self.tasks
            .create(CreateBotTaskInput {
                title: title.to_owned(),
                assigned_agent: Some(agent.to_owned()),
                priority: Some(priority.to_owned()),
                areas: areas.iter().map(|a| (*a).to_owned()).collect(),
                created_by: Some(creator.to_owned()),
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
    ("00000000-0000-4000-8000-000000000003", None),
    (
        "00000000-0000-4000-8000-000000000001",
        Some("00000000-0000-4000-8000-000000000003"),
    ),
    (
        "00000000-0000-4000-8000-000000000002",
        Some("00000000-0000-4000-8000-000000000003"),
    ),
    ("00000000-0000-4000-8000-000000000004", None),
];

#[tokio::test]
async fn done_task_hands_the_bot_its_most_urgent_backlog_task() {
    let f = fixture(TEAM).await;
    let first = f
        .task(
            "Build login",
            "00000000-0000-4000-8000-000000000001",
            "medium",
            &[],
        )
        .await;
    let _low = f
        .task(
            "Polish copy",
            "00000000-0000-4000-8000-000000000001",
            "low",
            &[],
        )
        .await;
    let urgent = f
        .task(
            "Fix crash",
            "00000000-0000-4000-8000-000000000001",
            "urgent",
            &[],
        )
        .await;
    let msg = f
        .dispatch(&first, "00000000-0000-4000-8000-000000000003")
        .await;
    f.mark(&first, "done").await;

    let after = settle_and_pull(
        f.pool.clone(),
        &f.messages,
        "00000000-0000-4000-8000-000000000001",
        &msg,
    )
    .await
    .unwrap();
    let AfterTurn::Pulled { next, message_id } = after else {
        panic!("expected a pull, got {after:?}");
    };
    assert_eq!(next.id, urgent.id);
    assert_eq!(next.status, BotTaskStatus::InProgress);
    let inbox = f
        .messages
        .inbox("00000000-0000-4000-8000-000000000001", true)
        .await
        .unwrap();
    let handed = inbox.iter().find(|m| m.id == message_id).unwrap();
    assert_eq!(
        handed.from_agent, "00000000-0000-4000-8000-000000000003",
        "the next task comes from the bot's manager"
    );
    assert!(handed.content.contains(&urgent.id));
    assert!(handed.content.contains("`complete`"));
    assert_eq!(
        HierarchyStore::new(f.pool.clone())
            .autopull_streak("00000000-0000-4000-8000-000000000001")
            .await
            .unwrap(),
        1
    );
}

#[tokio::test]
async fn unmarked_task_stays_in_progress_and_nothing_is_pulled() {
    let f = fixture(TEAM).await;
    let first = f
        .task(
            "Build login",
            "00000000-0000-4000-8000-000000000001",
            "medium",
            &[],
        )
        .await;
    f.task(
        "Next thing",
        "00000000-0000-4000-8000-000000000001",
        "medium",
        &[],
    )
    .await;
    let msg = f
        .dispatch(&first, "00000000-0000-4000-8000-000000000003")
        .await;

    let after = settle_and_pull(
        f.pool.clone(),
        &f.messages,
        "00000000-0000-4000-8000-000000000001",
        &msg,
    )
    .await
    .unwrap();
    assert!(matches!(
        after,
        AfterTurn::Settled(TurnTaskOutcome::Unmarked(_))
    ));
    assert_eq!(
        f.tasks.get(&first.id).await.unwrap().unwrap().status,
        BotTaskStatus::InProgress
    );
    assert!(f.tasks.notes(&first.id).await.unwrap()[0]
        .body
        .contains("without marking"));
    assert_eq!(
        f.tasks
            .in_progress_count("00000000-0000-4000-8000-000000000001")
            .await
            .unwrap(),
        1
    );
}

#[tokio::test]
async fn blocked_paused_or_long_streak_stops_the_pull() {
    let f = fixture(TEAM).await;
    let hierarchy = HierarchyStore::new(f.pool.clone());

    let a = f
        .task("A", "00000000-0000-4000-8000-000000000001", "medium", &[])
        .await;
    f.task("B", "00000000-0000-4000-8000-000000000001", "medium", &[])
        .await;
    let msg = f.dispatch(&a, "00000000-0000-4000-8000-000000000003").await;
    f.mark(&a, "needs_you").await;
    let after = settle_and_pull(
        f.pool.clone(),
        &f.messages,
        "00000000-0000-4000-8000-000000000001",
        &msg,
    )
    .await
    .unwrap();
    assert!(matches!(
        after,
        AfterTurn::Settled(TurnTaskOutcome::Stopped(_))
    ));

    let c = f
        .task("C", "00000000-0000-4000-8000-000000000002", "medium", &[])
        .await;
    f.task("D", "00000000-0000-4000-8000-000000000002", "medium", &[])
        .await;
    hierarchy
        .set_autopull_paused("00000000-0000-4000-8000-000000000002", true)
        .await
        .unwrap();
    let msg = f.dispatch(&c, "00000000-0000-4000-8000-000000000003").await;
    f.mark(&c, "done").await;
    let after = settle_and_pull(
        f.pool.clone(),
        &f.messages,
        "00000000-0000-4000-8000-000000000002",
        &msg,
    )
    .await
    .unwrap();
    assert!(matches!(
        after,
        AfterTurn::Settled(TurnTaskOutcome::Done(_))
    ));

    let e = f
        .task("E", "00000000-0000-4000-8000-000000000004", "medium", &[])
        .await;
    let next = f
        .task("F", "00000000-0000-4000-8000-000000000004", "medium", &[])
        .await;
    for _ in 0..MAX_AUTOPULL_STREAK {
        hierarchy
            .bump_autopull_streak("00000000-0000-4000-8000-000000000004")
            .await
            .unwrap();
    }
    let msg = f.dispatch(&e, &f.main_id).await;
    f.mark(&e, "done").await;
    let after = settle_and_pull(
        f.pool.clone(),
        &f.messages,
        "00000000-0000-4000-8000-000000000004",
        &msg,
    )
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
        .task(
            "Build login",
            "00000000-0000-4000-8000-000000000001",
            "medium",
            &["desktop/auth"],
        )
        .await;
    let msg = f
        .dispatch(&mine, "00000000-0000-4000-8000-000000000003")
        .await;
    f.task(
        "Write tests",
        "00000000-0000-4000-8000-000000000001",
        "high",
        &[],
    )
    .await;
    let theirs = f
        .task(
            "Release notes",
            "00000000-0000-4000-8000-000000000004",
            "medium",
            &[],
        )
        .await;
    f.mark(&theirs, "in_progress").await;
    f.tasks
        .add_note(
            &mine.id,
            "00000000-0000-4000-8000-000000000003",
            "Use the new token API",
        )
        .await
        .unwrap();
    f.tasks
        .add_note(
            &mine.id,
            "00000000-0000-4000-8000-000000000001",
            "my own progress note",
        )
        .await
        .unwrap();

    assert!(board_context(
        f.pool.clone(),
        "00000000-0000-4000-8000-000000000001",
        "unrelated"
    )
    .await
    .unwrap()
    .is_none());
    let ctx = board_context(
        f.pool.clone(),
        "00000000-0000-4000-8000-000000000001",
        &msg.id,
    )
    .await
    .unwrap()
    .unwrap();
    assert!(ctx.contains("You report to 00000000-0000-4000-8000-000000000003."));
    assert!(
        !ctx.contains(&format!("(task {})", mine.id)),
        "the task brief already names this turn's task and says to mark it complete"
    );
    assert!(ctx.contains("00000000-0000-4000-8000-000000000003: Use the new token API"));
    assert!(!ctx.contains("my own progress note"));
    assert!(!ctx.contains("Write tests"));
    assert!(!ctx.contains("Release notes"));
    let team = team_now_lines(&f.tasks, &f.messages).await.unwrap();
    assert!(team.iter().any(|line| line.contains("Release notes")));
    assert!(
        !ctx.contains("- 00000000-0000-4000-8000-000000000001: in progress"),
        "own work is not listed as team work"
    );

    let again = board_context(
        f.pool.clone(),
        "00000000-0000-4000-8000-000000000001",
        &msg.id,
    )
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
        .task(
            "Login flow checks",
            "00000000-0000-4000-8000-000000000002",
            "medium",
            &["desktop/auth"],
        )
        .await;
    f.mark(&qa, "in_progress").await;
    let dev = f
        .task_by(
            "00000000-0000-4000-8000-000000000001",
            "Rework login",
            "00000000-0000-4000-8000-000000000001",
            "medium",
            &["desktop/auth/token"],
        )
        .await;
    f.mark(&dev, "in_progress").await;
    let unrelated = f
        .task(
            "Music player",
            "00000000-0000-4000-8000-000000000004",
            "medium",
            &["desktop/music"],
        )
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
    assert!(f.tasks.notes(&dev.id).await.unwrap()[0]
        .body
        .contains("00000000-0000-4000-8000-000000000002"));
    assert!(f.tasks.notes(&qa.id).await.unwrap()[0]
        .body
        .contains("00000000-0000-4000-8000-000000000001"));
    let pm_inbox = f
        .messages
        .inbox("00000000-0000-4000-8000-000000000003", true)
        .await
        .unwrap();
    assert_eq!(pm_inbox.len(), 1);
    assert!(pm_inbox[0].content.contains("Possible overlap"));

    flag_overlaps(f.pool.clone(), &f.messages, &dev)
        .await
        .unwrap();
    assert_eq!(
        f.messages
            .inbox("00000000-0000-4000-8000-000000000003", true)
            .await
            .unwrap()
            .len(),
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
        archived_at: None,
        keep: false,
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
    let qa = f
        .task(
            "Auth checks",
            "00000000-0000-4000-8000-000000000002",
            "medium",
            &["src/auth"],
        )
        .await;
    f.mark(&qa, "in_progress").await;
    let warning = area_warning(
        f.pool.clone(),
        "00000000-0000-4000-8000-000000000001",
        "/ws/src/auth/token.rs",
    )
    .await
    .unwrap();
    assert!(warning.contains("00000000-0000-4000-8000-000000000002 is working on \"Auth checks\""));
    assert!(area_warning(
        f.pool.clone(),
        "00000000-0000-4000-8000-000000000002",
        "/ws/src/auth/token.rs"
    )
    .await
    .is_none());
    assert!(area_warning(
        f.pool.clone(),
        "00000000-0000-4000-8000-000000000001",
        "/ws/src/ui/app.rs"
    )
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
                    assigned_agent: Some("00000000-0000-4000-8000-000000000001".into()),
                    ..Default::default()
                })
                .await
                .unwrap(),
        );
    }
    let mut message = f
        .dispatch(&items[0], "00000000-0000-4000-8000-000000000003")
        .await;
    message.root_chat_conversation_id = Some("chat-a".into());
    message.root_run_id = Some("run-a".into());
    message.mission_id = Some("mission-a".into());
    f.mark(&items[0], "done").await;
    let AfterTurn::Pulled { next, message_id } = settle_and_pull(
        f.pool.clone(),
        &f.messages,
        "00000000-0000-4000-8000-000000000001",
        &message,
    )
    .await
    .unwrap() else {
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

#[tokio::test]
async fn task_comment_summary_excludes_other_cards_and_system_events() {
    let f = fixture(TEAM).await;
    let dev = "00000000-0000-4000-8000-000000000001";
    let task = f.task("Review", dev, "medium", &[]).await;
    let other = f.task("Other", dev, "medium", &[]).await;
    f.tasks
        .add_note(&other.id, "operator", "Other card")
        .await
        .unwrap();
    f.tasks.add_note(&task.id, "system", "Moved").await.unwrap();
    let question = f
        .tasks
        .add_note_detailed(
            &task.id,
            dev,
            "@operator ready?",
            "comment",
            None,
            vec!["operator".into()],
        )
        .await
        .unwrap();
    let summaries = f.tasks.comment_summaries_for(Some(&task.id)).await.unwrap();
    assert_eq!(summaries.len(), 1);
    let summary = &summaries[&task.id];
    assert_eq!(summary.comment_count, 1);
    assert!(summary.needs_operator_reply);
    assert_eq!(
        summary.latest_operator_mention.as_ref().unwrap().id,
        question.id
    );
    f.tasks.add_note(&task.id, "operator", "Yes").await.unwrap();
    let summaries = f.tasks.comment_summaries_for(Some(&task.id)).await.unwrap();
    let summary = &summaries[&task.id];
    assert_eq!(summary.comment_count, 2);
    assert!(!summary.needs_operator_reply);
    assert!(summary.latest_operator_mention.is_none());
}

#[tokio::test]
async fn comment_mentions_and_wake_targets_cover_jira_rules() {
    let f = fixture(&[]).await;
    let dev = "00000000-0000-4000-8000-000000000001";
    let qa = "00000000-0000-4000-8000-000000000002";
    let pm = "00000000-0000-4000-8000-000000000003";
    sqlx::query("INSERT INTO bots (id, slug, display_name) VALUES (?1, 'dev', 'Dev'), (?2, 'qa', 'QA'), (?3, 'pm', 'PM')")
        .bind(dev)
        .bind(qa)
        .bind(pm)
        .execute(f.pool.as_ref())
        .await
        .unwrap();

    let mentions = parse_comment_mentions(f.pool.as_ref(), "Hey @you and @qa plus @QA!")
        .await
        .unwrap();
    assert_eq!(mentions, vec!["operator".to_owned(), qa.to_owned()]);

    let mut task = f.task("Blocked task", dev, "medium", &[]).await;
    task.status = BotTaskStatus::NeedsYou;

    // 1A: Operator plain comment on blocked task wakes assignee and reopens to in_progress.
    assert_eq!(
        resolve_comment_wake_targets(&task, "operator", &[], None),
        (vec![dev.to_owned()], true)
    );

    // Operator tagging another bot wakes only that bot without reopening assignee.
    assert_eq!(
        resolve_comment_wake_targets(&task, "operator", &[qa.to_owned()], None),
        (vec![qa.to_owned()], false)
    );

    // Operator replying to assignee's comment reopens and wakes assignee.
    assert_eq!(
        resolve_comment_wake_targets(&task, "operator", &[], Some(dev)),
        (vec![dev.to_owned()], true)
    );

    // Bot tagging @operator does not wake any bot.
    assert_eq!(
        resolve_comment_wake_targets(&task, dev, &["operator".to_owned()], None),
        (Vec::<String>::new(), false)
    );

    // Bot tagging a teammate wakes that teammate.
    assert_eq!(
        resolve_comment_wake_targets(&task, dev, &[qa.to_owned()], None),
        (vec![qa.to_owned()], false)
    );
}

#[tokio::test]
async fn blocked_and_review_mentions_wake_teammates_but_wait_resumes_only_once() {
    use crate::{
        agent_manager::AgentManager, board_work::BoardWork, task_waits, tool_contract::ToolContext,
    };

    let f = fixture(&[]).await;
    let manager = Arc::new(AgentManager::with_pool(
        f.pool.clone(),
        f._dir.path().join("agents"),
    ));
    manager.hydrate().await.unwrap();
    let mut dev = crate::agent_manager::default_main_template();
    dev.id = "dev".into();
    dev.inbox_enabled = true;
    manager.save_bot(&dev).await.unwrap();
    let dev_id = manager.resolve("dev").unwrap();
    let work = BoardWork::new(
        f.pool.clone(),
        Arc::new(AgentMessageStore::new(f.pool.clone())),
        manager,
    );
    let dev_ctx = ToolContext {
        actor_id: dev_id.clone(),
        ..Default::default()
    };
    let main_ctx = ToolContext {
        actor_id: f.main_id.clone(),
        ..Default::default()
    };
    let owner = work.for_turn(&dev_ctx).await.unwrap();
    let main = work.for_turn(&main_ctx).await.unwrap();
    let task = f.task("Report", &dev_id, "high", &[]).await;
    let id = Some(task.id.clone());
    owner
        .complete(
            id.clone(),
            Some("blocked"),
            Some(format!("@{} need source", f.main_id)),
            None,
            vec![],
        )
        .await
        .unwrap();
    let messages = || {
        sqlx::query_scalar::<_, String>("SELECT to_agent FROM agent_messages ORDER BY rowid")
            .fetch_all(f.pool.as_ref())
    };
    assert_eq!(messages().await.unwrap(), std::slice::from_ref(&f.main_id));
    assert!(!f.tasks.comment_summaries().await.unwrap()[&task.id].needs_operator_reply);
    task_waits::arm(
        &f.pool,
        &dev_id,
        &task.id,
        task_waits::Signal::Note(f.main_id.clone()),
        "Need source",
        None,
    )
    .await
    .unwrap();
    let unrelated = f
        .tasks
        .add_note(&task.id, "operator", "Still pending")
        .await
        .unwrap();
    assert_eq!(
        task_waits::note_resume_owner(&f.pool, &unrelated)
            .await
            .unwrap()
            .as_ref(),
        Some(&dev_id)
    );
    let mut cards = [serde_json::json!({"id": task.id})];
    task_waits::decorate(&f.pool, &mut cards).await.unwrap();
    assert_eq!(cards[0]["wait"]["answered"], false);
    let answer = main
        .add_note(id.clone(), Some("@dev source attached".into()), None)
        .await
        .unwrap();
    task_waits::tick(&f.messages).await.unwrap();
    task_waits::tick(&f.messages).await.unwrap();
    assert_eq!(
        task_waits::note_resume_owner(&f.pool, &answer)
            .await
            .unwrap()
            .as_ref(),
        Some(&dev_id)
    );
    task_waits::decorate(&f.pool, &mut cards).await.unwrap();
    assert_eq!(cards[0]["wait"]["answered"], true);
    assert_eq!(messages().await.unwrap(), [f.main_id.clone(), dev_id]);
    assert_eq!(
        f.tasks.get(&task.id).await.unwrap().unwrap().status,
        BotTaskStatus::InProgress
    );
    owner
        .complete(
            id,
            Some("review"),
            Some("@operator approve publication?".into()),
            None,
            vec![],
        )
        .await
        .unwrap();
    assert!(f.tasks.comment_summaries().await.unwrap()[&task.id].needs_operator_reply);
    assert_eq!(
        f.tasks.get(&task.id).await.unwrap().unwrap().status,
        BotTaskStatus::NeedsYou
    );
    assert_eq!(messages().await.unwrap().len(), 2);
}
