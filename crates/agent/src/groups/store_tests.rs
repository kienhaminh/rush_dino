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
    let cancelled: i64 =
        sqlx::query_scalar("SELECT cancelled FROM group_wakes WHERE group_message_id=?1")
            .bind(&post.id)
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
async fn open_question_reply_and_silence_share_one_transcript_without_a_card() {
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
    let wake = |bot: String| {
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, String>("SELECT message_id FROM group_wakes WHERE bot_id=?")
                .bind(bot)
                .fetch_one(pool.as_ref())
                .await
                .unwrap()
        }
    };
    let quiet = wake(bots[2].clone()).await;
    wakes::after_turn(&store, &quiet, " [NO_REPLY] ")
        .await
        .unwrap();
    wakes::after_turn(&store, &quiet, "late duplicate")
        .await
        .unwrap();
    let analyst = wake(bots[1].clone()).await;
    wakes::after_turn(&store, &analyst, "A baseline.")
        .await
        .unwrap();
    let view = groups.get("operator", &group.id, None, 20).await.unwrap();
    assert_eq!(view.messages.len(), 2);
    assert_eq!(view.messages[1].deliveries[0].bot_id, bots[0]);
    assert!(view.messages[0]
        .deliveries
        .iter()
        .all(|d| d.state == "processed"));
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
async fn larger_groups_prefer_matching_roles_and_bound_automatic_replies() {
    let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    let store = Arc::new(AgentMessageStore::new(pool.clone()));
    let groups = Groups::new(store.clone());
    let mut bots = Vec::new();
    for n in 0..6 {
        let id = uuid::Uuid::new_v4().to_string();
        sqlx::query("INSERT INTO bots(id,slug,description) VALUES(?,?,?)")
            .bind(&id)
            .bind(format!("peer-{n}"))
            .bind(if n == 5 { "inventory" } else { "" })
            .execute(pool.as_ref())
            .await
            .unwrap();
        bots.push(id);
    }
    let group = groups
        .create(
            "operator",
            CreateGroup {
                title: "Operations".into(),
                lead: bots[0].clone(),
                members: bots.clone(),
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
                body: "Inventory forecast?".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(post.deliveries.len(), 4);
    assert!(post.deliveries.iter().any(|d| d.bot_id == bots[5]));
    let ping = groups
        .post(
            "operator",
            &group.id,
            PostMessage {
                body: "@peer-0 start".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    for n in 0..12 {
        let wake: String = sqlx::query_scalar("SELECT w.message_id FROM group_wakes w JOIN agent_messages a ON a.id=w.message_id WHERE w.root_operator_id=? AND a.state='pending'")
            .bind(&ping.id).fetch_one(pool.as_ref()).await.unwrap();
        wakes::after_turn(
            &store,
            &wake,
            &format!("@peer-{} question {n}", (n + 1) % 2),
        )
        .await
        .unwrap();
    }
    let count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM group_wakes WHERE root_operator_id=?")
            .bind(&ping.id)
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
    assert_eq!(count, 12);
}
