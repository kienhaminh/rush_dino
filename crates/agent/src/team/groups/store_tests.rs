use super::*;
use std::sync::Arc;

#[tokio::test]
async fn access_paging_and_transactional_wakes() {
    let dir = tempfile::tempdir().unwrap();
    let pool = Arc::new(
        rushdino_common::test_db::file_pool(&dir.path().join("groups.db"))
            .await
            .unwrap(),
    );
    sqlx::query("INSERT INTO bots(id,slug,display_name) VALUES('00000000-0000-4000-8000-000000000001','alice','Alice'),('00000000-0000-4000-8000-000000000002','bob','Bob'),('00000000-0000-4000-8000-000000000003','outsider','Outsider')").execute(pool.as_ref()).await.unwrap();
    let groups = Groups::new(Arc::new(AgentMessageStore::new(pool.clone())));
    let group = groups
        .create(
            "operator",
            CreateGroup {
                title: "Planning".into(),
                members: vec!["alice".into(), "bob".into()],
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(group.members.len(), 3);
    assert!(groups
        .get("00000000-0000-4000-8000-000000000003", &group.id, None, 20)
        .await
        .is_err());
    assert!(groups
        .update(
            "00000000-0000-4000-8000-000000000001",
            &group.id,
            UpdateGroup {
                title: Some("No".into()),
                ..Default::default()
            }
        )
        .await
        .is_err());
    let post = groups
        .post(
            "operator",
            &group.id,
            PostMessage {
                body: "Hello, @alice!".into(),
                request_id: Some("request-1".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(post.deliveries.len(), 1);
    assert_eq!(
        post.deliveries[0].bot_id,
        "00000000-0000-4000-8000-000000000001"
    );
    let duplicate = groups
        .post(
            "operator",
            &group.id,
            PostMessage {
                body: "Hello, @alice!".into(),
                request_id: Some("request-1".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(duplicate.id, post.id);
    for (body, parent_id, silent) in [
        ("different", None, false),
        ("Hello, @alice!", Some(post.id.clone()), false),
        ("Hello, @alice!", None, true),
    ] {
        let err = groups
            .post(
                "operator",
                &group.id,
                PostMessage {
                    body: body.into(),
                    parent_id,
                    silent,
                    request_id: Some("request-1".into()),
                },
            )
            .await
            .unwrap_err();
        assert!(matches!(err, rushdino_common::AppError::Conflict(_)));
    }
    let note = groups
        .post(
            "00000000-0000-4000-8000-000000000001",
            &group.id,
            PostMessage {
                body: "@bob note".into(),
                silent: true,
                parent_id: Some(post.id.clone()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(note.deliveries.is_empty());
    let page = groups.get("operator", &group.id, None, 1).await.unwrap();
    assert!(page.has_more);
    assert_eq!(page.messages[0].id, note.id);
    let older = groups
        .get("operator", &group.id, Some(page.messages[0].seq), 1)
        .await
        .unwrap();
    assert!(!older.has_more);
    assert_eq!(older.messages[0].id, post.id);
    assert!(groups
        .post(
            "operator",
            &group.id,
            PostMessage {
                body: "bad parent".into(),
                parent_id: Some("unknown".into()),
                ..Default::default()
            }
        )
        .await
        .is_err());
}

#[tokio::test]
async fn removal_invalidates_wakes_and_deleted_lead_moves_to_main() {
    let dir = tempfile::tempdir().unwrap();
    let pool = Arc::new(
        rushdino_common::test_db::file_pool(&dir.path().join("groups.db"))
            .await
            .unwrap(),
    );
    let alice = "00000000-0000-4000-8000-000000000001";
    sqlx::query("INSERT INTO bots(id,slug) VALUES(?1,'alice')")
        .bind(alice)
        .execute(pool.as_ref())
        .await
        .unwrap();
    let groups = Groups::new(Arc::new(AgentMessageStore::new(pool.clone())));
    let group = groups
        .create(
            "operator",
            CreateGroup {
                title: "Planning".into(),
                members: vec!["alice".into()],
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let post = groups
        .post(
            "operator",
            &group.id,
            PostMessage {
                body: "@alice please".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    groups
        .update(
            "operator",
            &group.id,
            UpdateGroup {
                remove: vec![alice.into()],
                ..Default::default()
            },
        )
        .await
        .unwrap();
    groups
        .update(
            "operator",
            &group.id,
            UpdateGroup {
                add: vec![alice.into()],
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let cancelled: i64 = sqlx::query_scalar(
        "SELECT cancelled FROM group_wakes WHERE group_message_id=?1 AND bot_id=?2",
    )
    .bind(&post.id)
    .bind(alice)
    .fetch_one(pool.as_ref())
    .await
    .unwrap();
    assert_eq!(cancelled, 1);
    groups
        .update(
            "operator",
            &group.id,
            UpdateGroup {
                lead: Some(alice.into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    sqlx::query("DELETE FROM bots WHERE id=?1")
        .bind(alice)
        .execute(pool.as_ref())
        .await
        .unwrap();
    let group = groups
        .get("operator", &group.id, None, 10)
        .await
        .unwrap()
        .group;
    assert!(group
        .members
        .iter()
        .any(|m| m.slug == "main" && m.id == group.lead));
    assert!(!group.members.iter().any(|m| m.id == alice));
}

#[tokio::test]
async fn bot_message_routes_mentions_and_retries_idempotently() {
    let dir = tempfile::tempdir().unwrap();
    let pool = Arc::new(
        rushdino_common::test_db::file_pool(&dir.path().join("groups.db"))
            .await
            .unwrap(),
    );
    let alice = "00000000-0000-4000-8000-000000000001";
    let bob = "00000000-0000-4000-8000-000000000002";
    let outsider = "00000000-0000-4000-8000-000000000003";
    sqlx::query("INSERT INTO bots(id,slug) VALUES(?1,'alice'),(?2,'bob'),(?3,'outsider')")
        .bind(alice)
        .bind(bob)
        .bind(outsider)
        .execute(pool.as_ref())
        .await
        .unwrap();
    let groups = Groups::new(Arc::new(AgentMessageStore::new(pool.clone())));
    let group = groups
        .create(
            "operator",
            CreateGroup {
                title: "Discussion".into(),
                members: vec!["alice".into(), "bob".into()],
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let parent = groups
        .post(
            "operator",
            &group.id,
            PostMessage {
                body: "A note".into(),
                silent: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let req = PostMessage {
        body: "@bob, please discuss. @alice".into(),
        parent_id: Some(parent.id),
        request_id: Some("start-1".into()),
        ..Default::default()
    };
    assert!(groups.post(outsider, &group.id, req.clone()).await.is_err());
    let post = groups.post(alice, &group.id, req.clone()).await.unwrap();
    assert!(!post.silent);
    assert_eq!(post.deliveries.len(), 1);
    assert_eq!(post.deliveries[0].bot_id, bob);
    let root: String =
        sqlx::query_scalar("SELECT root_operator_id FROM group_messages WHERE id=?1")
            .bind(&post.id)
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
    assert_eq!(root, post.id);
    let retry = groups.post(alice, &group.id, req.clone()).await.unwrap();
    assert_eq!(retry.id, post.id);
    assert_eq!(retry.deliveries.len(), 1);
    assert!(matches!(
        groups
            .post(
                alice,
                &group.id,
                PostMessage {
                    silent: true,
                    ..req
                }
            )
            .await
            .unwrap_err(),
        rushdino_common::AppError::Conflict(_)
    ));
    let note = groups
        .post(
            alice,
            &group.id,
            PostMessage {
                body: "@bob note".into(),
                silent: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(note.silent);
    assert!(note.deliveries.is_empty());
}

#[tokio::test]
async fn a_reply_reaches_the_bot_it_answers_unless_it_names_another() {
    let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    let store = Arc::new(AgentMessageStore::new(pool.clone()));
    let groups = Groups::new(store.clone());
    let mut bots = Vec::new();
    for slug in ["owner", "analyst", "writer"] {
        let id = uuid::Uuid::new_v4().to_string();
        sqlx::query("INSERT INTO bots(id,slug) VALUES(?,?)")
            .bind(&id)
            .bind(slug)
            .execute(pool.as_ref())
            .await
            .unwrap();
        bots.push(id);
    }
    let group = groups
        .create(
            &bots[0],
            CreateGroup {
                title: "Launch".into(),
                lead: bots[0].clone(),
                members: bots[1..].to_vec(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    // A plain bot post wakes nobody.
    let post = groups
        .post(
            &bots[0],
            &group.id,
            PostMessage {
                body: "What is missing?".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(post.deliveries.is_empty());
    let post = groups
        .post(
            &bots[0],
            &group.id,
            PostMessage {
                body: "@analyst @writer review".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(post.deliveries.len(), 2);
    assert!(post.deliveries.iter().all(|d| d.bot_id != bots[0]));
    let analyst: String = sqlx::query_scalar("SELECT message_id FROM group_wakes WHERE bot_id=?")
        .bind(&bots[1])
        .fetch_one(pool.as_ref())
        .await
        .unwrap();
    wakes::claim(&store, &analyst, "run").await;
    wakes::after_turn(&store, &analyst, "run", "A baseline.")
        .await
        .unwrap();
    wakes::after_turn(&store, &analyst, "run", "late duplicate")
        .await
        .unwrap();
    let view = groups.get("operator", &group.id, None, 20).await.unwrap();
    assert_eq!(view.messages.len(), 3);
    // An unmentioned answer does not bounce back to the asker.
    assert!(view.messages[2].deliveries.is_empty());
    // An unmentioned operator message wakes the lead.
    let lead_post = groups
        .post(
            "operator",
            &group.id,
            PostMessage {
                body: "Anyone here?".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(lead_post.deliveries.len(), 1);
    assert_eq!(lead_post.deliveries[0].bot_id, bots[0]);
    let reply = groups
        .post(
            "operator",
            &group.id,
            PostMessage {
                body: "Which period?".into(),
                parent_id: Some(view.messages[2].id.clone()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(reply.deliveries.len(), 1);
    assert_eq!(reply.deliveries[0].bot_id, bots[1]);
    let redirected = groups
        .post(
            "operator",
            &group.id,
            PostMessage {
                body: "@writer can you add this?".into(),
                parent_id: Some(view.messages[2].id.clone()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(redirected.deliveries.len(), 1);
    assert_eq!(redirected.deliveries[0].bot_id, bots[2]);
}

#[tokio::test]
async fn a_file_chat_only_admits_selected_bots() {
    let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    let groups = Groups::new(Arc::new(AgentMessageStore::new(pool.clone())));
    let add = |slug: &'static str| {
        let pool = pool.clone();
        async move {
            sqlx::query("INSERT INTO bots(id,slug,inbox_enabled) VALUES(?,?,1)")
                .bind(uuid::Uuid::new_v4().to_string())
                .bind(slug)
                .execute(pool.as_ref())
                .await
                .unwrap();
        }
    };
    add("drums").await;
    add("lyrics").await;
    sqlx::query("INSERT INTO spaces(id,name,path) VALUES('s','My Space','')")
        .execute(pool.as_ref())
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO conversations(id,title,source,created_at,updated_at) VALUES('c','t','ui','now','now')",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();
    sqlx::query("INSERT INTO space_files(id,space_id,path,conversation_id,mission_id,created_at,updated_at) VALUES('f','s','Songs/One.song','c','space-file-f','now','now')")
        .execute(pool.as_ref())
        .await
        .unwrap();
    // What was said here while only Main answered.
    sqlx::query(
        "INSERT INTO messages(id,conversation_id,role,content,created_at) VALUES \
           ('1','c','user','[Space: My Space | File: Songs/One.song]' || char(10,10) || 'Add a verse','2026-01-01T00:00:01Z'), \
           ('2','c','assistant','','2026-01-01T00:00:02Z'), \
           ('3','c','tool','{}','2026-01-01T00:00:03Z'), \
           ('4','c','assistant','Added.','2026-01-01T00:00:06Z')",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO bot_messages(id,from_agent,to_agent,content,kind,state,mission_id,created_at) \
         SELECT 'a',m.id,l.id,'write it','request','processed','space-file-f','2026-01-01T00:00:04Z' \
         FROM bots m, bots l WHERE m.is_main=1 AND l.slug='lyrics' \
         UNION ALL \
         SELECT 'b',l.id,m.id,'done','reply','processed','space-file-f','2026-01-01T00:00:05Z' \
         FROM bots m, bots l WHERE m.is_main=1 AND l.slug='lyrics'",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();
    let id = groups.for_file("f").await.unwrap();
    let said: Vec<_> = groups
        .get("operator", &id, None, 50)
        .await
        .unwrap()
        .messages
        .into_iter()
        .map(|message| (message.author == "operator", message.body))
        .collect();
    assert_eq!(
        said,
        [
            (true, "Add a verse".to_owned()),
            (false, "@lyrics write it".to_owned()),
            (false, "done".to_owned()),
            (false, "Added.".to_owned()),
        ]
    );
    let slugs =
        |group: &Group| -> Vec<String> { group.members.iter().map(|m| m.slug.clone()).collect() };
    let group = groups.get("operator", &id, None, 1).await.unwrap().group;
    assert_eq!(group.title, "One.song");
    assert!(group.members.is_empty());
    assert!(group.lead.is_empty());
    assert!(
        groups.list("operator").await.unwrap().is_empty(),
        "a file's chat is not listed with the groups"
    );
    add("mixer").await;
    assert_eq!(groups.for_file("f").await.unwrap(), id);
    let view = groups.get("operator", &id, None, 50).await.unwrap();
    assert_eq!(view.messages.len(), 4, "carried over once");
    let group = groups.get("operator", &id, None, 1).await.unwrap().group;
    assert!(!slugs(&group).contains(&"mixer".to_owned()));
    assert!(!slugs(&group).contains(&"drums".to_owned()));

    // Its turns know the file and work on its mission.
    let post = groups
        .post(
            "operator",
            &id,
            PostMessage {
                body: "@lyrics a verse".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let (wake, mission): (String, Option<String>) = sqlx::query_as(
        "SELECT a.id,a.mission_id FROM group_wakes w JOIN bot_messages a ON a.id=w.message_id WHERE w.group_message_id=?",
    )
    .bind(&post.id)
    .fetch_one(pool.as_ref())
    .await
    .unwrap();
    let group = groups.get("operator", &id, None, 1).await.unwrap().group;
    assert_eq!(slugs(&group), ["lyrics"]);
    assert_eq!(group.lead, group.members[0].id);
    assert_eq!(mission.as_deref(), Some("space-file-f"));
    let input = wakes::turn_input(&pool, &wake)
        .await
        .unwrap()
        .unwrap()
        .prompt;
    assert!(input.contains("Songs/One.song"), "{input}");
}

#[tokio::test]
async fn mention_grants_are_shared_across_groups_restarts_and_racing_branches() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("discussion.db");
    let pool = Arc::new(rushdino_common::test_db::file_pool(&db).await.unwrap());
    let groups = Groups::new(Arc::new(AgentMessageStore::new(pool.clone())));
    let mut bots = vec![];
    for slug in ["host", "alice", "zed", "bob"] {
        let id = uuid::Uuid::new_v4().to_string();
        sqlx::query("INSERT INTO bots(id,slug) VALUES(?,?)")
            .bind(&id)
            .bind(slug)
            .execute(&*pool)
            .await
            .unwrap();
        bots.push(id);
    }
    let mut ids = vec![];
    for title in ["One", "Two"] {
        ids.push(
            groups
                .create(
                    "operator",
                    CreateGroup {
                        title: title.into(),
                        lead: bots[0].clone(),
                        members: bots.clone(),
                        ..Default::default()
                    },
                )
                .await
                .unwrap()
                .id,
        );
    }
    let send = |n| PostMessage {
        body: format!(
            "> @alice\n\n`@alice` @host @outsider @zed @zed review {n}\n\n~~~\n@bob\n~~~"
        ),
        ..Default::default()
    };
    for n in 0..10 {
        let post = groups
            .post_from_turn(&bots[0], &ids[n % 2], send(n), PostOrigin::Request("root"))
            .await
            .unwrap();
        assert_eq!(post.deliveries.len(), 1);
        assert_eq!(post.deliveries[0].bot_id, bots[2]);
    }
    groups.stop(&ids[0]).await.unwrap();
    assert!(groups
        .post_from_turn(&bots[0], &ids[0], send(11), PostOrigin::Request("root"))
        .await
        .is_err());
    pool.close().await;
    let pool = Arc::new(rushdino_common::test_db::file_pool(&db).await.unwrap());
    let groups = Groups::new(Arc::new(AgentMessageStore::new(pool.clone())));
    let branch = |n| {
        groups.post_from_turn(
            &bots[0],
            &ids[1],
            PostMessage {
                body: format!("@zed @bob @alice branch {n}"),
                ..Default::default()
            },
            PostOrigin::Request("root"),
        )
    };
    let (a, b) = tokio::join!(branch(1), branch(2));
    assert_eq!(a.unwrap().deliveries.len() + b.unwrap().deliveries.len(), 2);
    let totals:(i64,i64)=sqlx::query_as("SELECT COUNT(*),(SELECT COUNT(*) FROM group_messages WHERE silent=1) FROM group_mention_grants").fetch_one(&*pool).await.unwrap();
    assert_eq!(totals, (12, 1));
}

#[tokio::test]
async fn coordinator_and_completion_follow_the_exact_active_claim() {
    let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    let store = Arc::new(AgentMessageStore::new(pool.clone()));
    let groups = Groups::new(store.clone());
    let mut bots = vec![];
    for slug in ["zed", "alice", "lead"] {
        let id = uuid::Uuid::new_v4().to_string();
        sqlx::query("INSERT INTO bots(id,slug) VALUES(?,?)")
            .bind(&id)
            .bind(slug)
            .execute(&*pool)
            .await
            .unwrap();
        bots.push(id);
    }
    let group = groups
        .create(
            "operator",
            CreateGroup {
                title: "Media".into(),
                lead: bots[2].clone(),
                members: bots.clone(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    for (body, idx) in [
        ("@zed @alice", 0),
        ("@zed @lead", 2),
        ("lead: @alice @lead", 1),
    ] {
        let post = groups
            .post(
                "operator",
                &group.id,
                PostMessage {
                    body: body.into(),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        let wake: String = sqlx::query_scalar(
            "SELECT message_id FROM group_wakes WHERE group_message_id=? AND bot_id=?",
        )
        .bind(&post.id)
        .bind(&bots[idx])
        .fetch_one(&*pool)
        .await
        .unwrap();
        wakes::claim(&store, &wake, "first").await;
        assert_eq!(
            task_source(&pool, "first").await.unwrap(),
            Some((group.id.clone(), post.id.clone(), true))
        );
        store.requeue(&wake).await.unwrap();
        wakes::after_turn(&store, &wake, "first", "late response")
            .await
            .unwrap();
        wakes::claim(&store, &wake, "retry").await;
        wakes::after_turn(&store, &wake, "first", "stale response")
            .await
            .unwrap();
        assert!(groups
            .post_from_turn(
                &bots[idx],
                &group.id,
                PostMessage {
                    body: "late post".into(),
                    ..Default::default()
                },
                PostOrigin::GroupRun("first")
            )
            .await
            .is_err());
        assert_eq!(groups.stop(&group.id).await.unwrap(), vec!["retry"]);
        wakes::after_turn(&store, &wake, "retry", "late @zed")
            .await
            .unwrap();
        let view = groups.get("operator", &group.id, None, 20).await.unwrap();
        assert_eq!(view.messages.last().unwrap().id, post.id);
        let origin = serde_json::json!({"channel":"group","conversationId":group.id,"replyBotId":bots[idx],"sourceMessageId":post.id,"requesterId":"local"});
        sqlx::query("INSERT INTO tasks(task_id,source_key,objective_key,origin,created_by,assignee_bot_id,execution_conversation_id,goal,status,result)
            VALUES (?1,?1,?1,?2,?3,?3,?1,'goal','done','done @zed')").bind(&wake).bind(origin.to_string()).bind(&bots[idx]).execute(&*pool).await.unwrap();
        sqlx::query("INSERT INTO task_deliveries VALUES (?1,?1,1,NULL,'done @zed','sending')")
            .bind(&wake)
            .execute(&*pool)
            .await
            .unwrap();
        for _ in 0..2 {
            deliver_task(&pool, &group.id, &bots[idx], &post.id, &wake, "done @zed")
                .await
                .unwrap();
        }
        let view = groups.get("operator", &group.id, None, 20).await.unwrap();
        assert_eq!(
            view.messages
                .iter()
                .filter(|m| m.parent_id.as_deref() == Some(&post.id))
                .count(),
            1
        );
        assert!(view.messages.last().unwrap().deliveries.is_empty());
        sqlx::query(
            "UPDATE tasks SET status='waiting',result=NULL,question_id=?1 WHERE task_id=?1",
        )
        .bind(&wake)
        .execute(&*pool)
        .await
        .unwrap();
        sqlx::query("UPDATE task_deliveries SET question_id=?1,status='sent' WHERE delivery_id=?1")
            .bind(&wake)
            .execute(&*pool)
            .await
            .unwrap();
        let answer = PostMessage {
            parent_id: Some(view.messages.last().unwrap().id.clone()),
            body: "Use the first draft".into(),
            request_id: Some(wake.clone()),
            ..Default::default()
        };
        for _ in 0..2 {
            assert!(groups
                .post("operator", &group.id, answer.clone())
                .await
                .unwrap()
                .deliveries
                .is_empty());
        }
        let saved: String =
            sqlx::query_scalar("SELECT answer FROM tasks WHERE task_id=? AND status='todo'")
                .bind(&wake)
                .fetch_one(&*pool)
                .await
                .unwrap();
        assert_eq!(saved, answer.body);
        let count = groups
            .get("operator", &group.id, None, 50)
            .await
            .unwrap()
            .messages
            .len();
        let late = PostMessage {
            request_id: Some(format!("late-{wake}")),
            body: "@zed late reply".into(),
            ..answer
        };
        assert!(matches!(
            groups.post("operator", &group.id, late).await,
            Err(rushdino_common::AppError::Conflict(_))
        ));
        assert_eq!(
            groups
                .get("operator", &group.id, None, 50)
                .await
                .unwrap()
                .messages
                .len(),
            count
        );
        let result = "ế".repeat(32_001);
        let delivery = format!("result-{wake}");
        sqlx::query("UPDATE tasks SET status='done',revision=2,result=? WHERE task_id=?")
            .bind(&result)
            .bind(&wake)
            .execute(&*pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO task_deliveries(delivery_id,task_id,revision,text,status) VALUES(?,?,2,?,'sending')").bind(&delivery).bind(&wake).bind(&result).execute(&*pool).await.unwrap();
        deliver_task(&pool, &group.id, &bots[idx], &post.id, &delivery, &result)
            .await
            .unwrap();
        let view = groups.get("operator", &group.id, None, 50).await.unwrap();
        let preview = view.messages.last().unwrap();
        assert!(preview.silent && preview.deliveries.is_empty());
        assert!(preview.body.contains("Board") && preview.body.contains(&wake));
        assert!(preview.body.ends_with("ế…") && preview.body.chars().count() < 32_000);
    }
}

#[tokio::test]
async fn unavailable_lead_never_falls_back_to_an_unrelated_member() {
    let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    let id = uuid::Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO bots(id,slug,inbox_enabled) VALUES(?,'paused',0)")
        .bind(&id)
        .execute(&*pool)
        .await
        .unwrap();
    let groups = Groups::new(Arc::new(AgentMessageStore::new(pool)));
    let group = groups
        .create(
            "operator",
            CreateGroup {
                title: "Design".into(),
                lead: id.clone(),
                members: vec![id, "main".into()],
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let post = groups
        .post(
            "operator",
            &group.id,
            PostMessage {
                body: "Anyone?".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(post.deliveries.is_empty());
    let view = groups.get("operator", &group.id, None, 10).await.unwrap();
    assert!(view.messages.last().unwrap().silent);
    assert!(view.messages.last().unwrap().body.contains("available"));
}
