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
    // A bot opens the chat: other available members wake, never the author.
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
    assert_eq!(post.deliveries.len(), 2);
    assert!(post.deliveries.iter().all(|d| d.bot_id != bots[0]));
    let analyst: String = sqlx::query_scalar("SELECT message_id FROM group_wakes WHERE bot_id=?")
        .bind(&bots[1])
        .fetch_one(pool.as_ref())
        .await
        .unwrap();
    wakes::after_turn(&store, &analyst, "A baseline.")
        .await
        .unwrap();
    wakes::after_turn(&store, &analyst, "late duplicate")
        .await
        .unwrap();
    let view = groups.get("operator", &group.id, None, 20).await.unwrap();
    assert_eq!(view.messages.len(), 2);
    // An unmentioned answer does not bounce back to the asker.
    assert!(view.messages[1].deliveries.is_empty());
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
                parent_id: Some(view.messages[1].id.clone()),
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
                parent_id: Some(view.messages[1].id.clone()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(redirected.deliveries.len(), 1);
    assert_eq!(redirected.deliveries[0].bot_id, bots[2]);
}

#[tokio::test]
async fn a_files_chat_holds_every_bot_except_those_removed_there() {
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
    assert_eq!(slugs(&group).len(), 3, "{:?}", slugs(&group));
    assert!(
        groups.list("operator").await.unwrap().is_empty(),
        "a file's chat is not listed with the groups"
    );
    groups
        .update(
            "operator",
            &id,
            UpdateGroup {
                remove: vec!["drums".into()],
                ..Default::default()
            },
        )
        .await
        .unwrap();
    add("mixer").await;
    assert_eq!(groups.for_file("f").await.unwrap(), id);
    let view = groups.get("operator", &id, None, 50).await.unwrap();
    assert_eq!(view.messages.len(), 4, "carried over once");
    let group = groups.get("operator", &id, None, 1).await.unwrap().group;
    assert!(slugs(&group).contains(&"mixer".to_owned()));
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
    assert_eq!(mission.as_deref(), Some("space-file-f"));
    let input = wakes::turn_input(&pool, &wake)
        .await
        .unwrap()
        .unwrap()
        .prompt;
    assert!(input.contains("Songs/One.song"), "{input}");
}
