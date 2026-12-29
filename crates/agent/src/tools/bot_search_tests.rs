use super::*;
use crate::engine::context::tools as context_tools;
use crate::{
    tasks::{NewTask, TaskOrigin},
    tool_contract::Tool,
    tool_registry::{SessionToolContext, ToolRegistry},
};
use rushdino_common::bot_identity::resolve;
use serde_json::json;

async fn fixture() -> Result<BotSearchTool> {
    let pool = rushdino_common::test_db::memory_pool().await?;
    for slug in ["mai", "linh", "disabled", "paused"] {
        sqlx::query(
            "INSERT INTO bots(id,slug,display_name,team_role,description,skills,system_prompt,inbox_enabled)
             VALUES(?,?,?,'Biên tập','Reviews scripts','video','private instructions',?)",
        )
        .bind(uuid::Uuid::new_v4().to_string())
        .bind(slug)
        .bind(slug)
        .bind(slug != "disabled")
        .execute(&pool)
        .await?;
    }
    sqlx::raw_sql(
        "INSERT INTO auto_pause(item_kind,item_id,paused_reason,paused_at,updated_at)
         SELECT 'agent',id,'auto_paused_failures','now','now' FROM bots WHERE slug='paused';
         INSERT INTO group_chats(id,title,lead,created_at,updated_at)
         SELECT 'edit','Editors',id,'now','now' FROM bots WHERE slug='mai';
         INSERT INTO group_members(group_id,bot_id) SELECT 'edit',id FROM bots WHERE slug IN ('mai','linh');",
    )
    .execute(&pool)
    .await?;
    Ok(BotSearchTool {
        pool: Arc::new(pool),
    })
}

#[tokio::test]
async fn direct_chat_initially_offers_the_directory_without_management_tools() {
    let tool = fixture().await.unwrap();
    let actor_id = resolve(&tool.pool, "mai").await.unwrap();
    let mut ctx = ToolContext {
        operator_chat_id: Some(crate::operator_chat::home_id(&actor_id)),
        actor_id,
        turn: TurnAuthority::Operator,
        desktop_turn: true,
        ..Default::default()
    };
    let tasks = crate::tools::tasks::TasksTool {
        pool: tool.pool.clone(),
        bots: Arc::new(crate::agent_manager::AgentManager::with_pool(
            tool.pool.clone(),
            Default::default(),
        )),
    };
    let session = SessionToolContext::new(vec![Arc::new(tool), Arc::new(tasks)]).workspace();
    let (registry, mut turn) = session.for_turn(&ToolRegistry::new());
    let initial = context_tools::prepare(&mut turn, &ctx, &registry, true)
        .await
        .definitions();
    assert_eq!(
        initial
            .iter()
            .map(|def| def.name.as_str())
            .collect::<Vec<_>>(),
        ["bot_search", "tasks"]
    );
    ctx.loop_id = Some("routine".into());
    assert!(context_tools::prepare(&mut turn, &ctx, &registry, true)
        .await
        .definitions()
        .is_empty());
    assert!(registry.get("manage_bots").is_none());
}

#[tokio::test]
async fn main_and_peers_find_active_teammates_by_public_details_only() {
    let tool = fixture().await.unwrap();
    let mut ctx = ToolContext {
        actor_id: resolve(&tool.pool, "main").await.unwrap(),
        turn: TurnAuthority::Operator,
        desktop_turn: true,
        ..Default::default()
    };
    let all = tool
        .call(
            &ctx,
            Args {
                offset: None,
                query: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(all["items"].as_array().unwrap().len(), 2);
    ctx.actor_id = resolve(&tool.pool, "mai").await.unwrap();
    ctx.turn = TurnAuthority::Agent;
    let found = tool
        .call(
            &ctx,
            Args {
                offset: None,
                query: Some("BIÊN video".into()),
            },
        )
        .await
        .unwrap();
    assert_eq!(
        found,
        json!({"items":[{
            "bot_id": resolve(&tool.pool, "linh").await.unwrap(), "slug":"linh", "display_name":"linh",
            "team_role":"Biên tập", "description":"Reviews scripts", "skills":"video"
        }]})
    );
    assert!(tool
        .execute_with_context(&ctx, json!({"group_id":"edit"}))
        .await
        .is_err());
    ctx.operator_chat_id = Some("telegram-dm:mai:1:2".into());
    assert!(!Tool::offered(&tool, &ctx));
    assert!(tool.execute_with_context(&ctx, json!({})).await.is_err());
    ctx.operator_chat_id = None;
    ctx.conversation_id = Some("inbox-mai@telegram-dm:mai:1:2".into());
    assert!(!Tool::offered(&tool, &ctx));
    ctx.conversation_id = Some("group:edit:mai".into());
    let group = tool
        .call(
            &ctx,
            Args {
                offset: None,
                query: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(group, found);
    ctx.turn = TurnAuthority::Background;
    assert!(tool
        .call(
            &ctx,
            Args {
                offset: None,
                query: None
            }
        )
        .await
        .is_err());
    ctx.turn = TurnAuthority::Agent;
    ctx.conversation_id = None;
    ctx.actor_id = resolve(&tool.pool, "paused").await.unwrap();
    assert_eq!(
        tool.call(
            &ctx,
            Args {
                offset: None,
                query: None
            }
        )
        .await
        .unwrap(),
        json!({"items":[]})
    );
    ctx.actor_id = uuid::Uuid::new_v4().to_string();
    assert!(tool
        .call(
            &ctx,
            Args {
                offset: None,
                query: None
            }
        )
        .await
        .is_err());
}

#[tokio::test]
async fn nested_group_worker_requires_current_lease_and_live_membership() {
    let tool = fixture().await.unwrap();
    let store = TaskStore::new(tool.pool.clone());
    let mai = resolve(&tool.pool, "mai").await.unwrap();
    let linh = resolve(&tool.pool, "linh").await.unwrap();
    let root = store
        .create_task(NewTask {
            origin: TaskOrigin {
                channel: "group".into(),
                conversation_id: "edit".into(),
                account_id: None,
                thread_id: None,
                requester_id: "local".into(),
                reply_bot_id: mai.clone(),
                source_message_id: "request".into(),
            },
            objective_key: "work".into(),
            goal: "Review drafts".into(),
            assignee_bot_id: mai.clone(),
            space_id: None,
            due_at: None,
        })
        .await
        .unwrap();
    let parent = store.claim(&root.task_id, 1).await.unwrap().unwrap();
    let child = store
        .create_child(&parent, "review", "Check claims", &linh)
        .await
        .unwrap();
    let lease = store.claim(&child.task_id, 1).await.unwrap().unwrap();
    let mut ctx = ToolContext {
        actor_id: linh,
        conversation_id: Some(child.execution_conversation_id),
        run_id: lease.task.run_id.clone(),
        trigger: crate::runtime_context::RunTrigger::Task,
        turn: TurnAuthority::Background,
        ..Default::default()
    };
    let found = tool
        .call(
            &ctx,
            Args {
                offset: None,
                query: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(found["items"].as_array().unwrap().len(), 1);
    assert_eq!(found["items"][0]["bot_id"], mai);
    assert!(found.get("alternatives").is_none());
    let miss = tool
        .call(
            &ctx,
            Args {
                offset: None,
                query: Some("proofreading".into()),
            },
        )
        .await
        .unwrap();
    assert_eq!(miss["items"], json!([]));
    assert_eq!(miss["eligible_count"], 1);
    assert_eq!(
        miss["alternatives"],
        json!([{
            "bot_id": mai, "display_name":"mai", "team_role":"Biên tập"
        }])
    );
    sqlx::query("DELETE FROM group_members WHERE group_id='edit' AND bot_id=?")
        .bind(&ctx.actor_id)
        .execute(&*tool.pool)
        .await
        .unwrap();
    assert_eq!(
        tool.call(
            &ctx,
            Args {
                offset: None,
                query: None
            }
        )
        .await
        .unwrap(),
        json!({"items":[]})
    );
    sqlx::query("INSERT INTO runtime_runs(id,kind,state,conversation_id,title,provider,model,created_at,updated_at,abort_requested)
        VALUES(?,'assistant','running',?,'test','p','m','now','now',1)")
        .bind(&ctx.run_id).bind(&ctx.conversation_id).execute(&*tool.pool).await.unwrap();
    assert!(tool
        .call(
            &ctx,
            Args {
                offset: None,
                query: None
            }
        )
        .await
        .is_err());
    ctx.run_id = parent.task.run_id;
    assert!(tool
        .call(
            &ctx,
            Args {
                offset: None,
                query: None
            }
        )
        .await
        .is_err());
}

#[tokio::test]
async fn discovery_pages_are_bounded_and_rank_expertise_across_keywords() {
    let tool = fixture().await.unwrap();
    let ctx = ToolContext {
        actor_id: resolve(&tool.pool, "main").await.unwrap(),
        turn: TurnAuthority::Operator,
        desktop_turn: true,
        ..Default::default()
    };
    for i in 0..8 {
        sqlx::query("INSERT INTO bots(id,slug,display_name,team_role,system_prompt,inbox_enabled) VALUES(?,?,?,'Analyst','private',1)")
            .bind(uuid::Uuid::new_v4().to_string()).bind(format!("analyst-{i}")).bind(format!("Analyst {i}")).execute(&*tool.pool).await.unwrap();
    }
    let first = tool.execute_with_context(&ctx, json!({})).await.unwrap();
    let page: Value = serde_json::from_str(&first).unwrap();
    assert_eq!(page["items"].as_array().unwrap().len(), 5);
    assert_eq!(page["next_offset"], 5);
    let next = tool
        .call(
            &ctx,
            Args {
                query: None,
                offset: Some(5),
            },
        )
        .await
        .unwrap();
    assert!(next.get("next_offset").is_none());
    assert_eq!(next["items"].as_array().unwrap().len(), 5);
    assert!(next["items"]
        .as_array()
        .unwrap()
        .iter()
        .all(|item| !page["items"].as_array().unwrap().contains(item)));
    let hits = tool
        .call(
            &ctx,
            Args {
                query: Some("editor, biên tập".into()),
                offset: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(hits["items"].as_array().unwrap().len(), 2);
}
