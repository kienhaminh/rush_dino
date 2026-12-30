use super::*;
use crate::engine::context::tools as context_tools;
use crate::{
    caller::TurnAuthority,
    tool_contract::{ToolCategory, ToolMetadata},
    tool_registry::{SessionToolContext, ToolRegistry},
};
use serde_json::{json, Value};

async fn authorize(
    pool: &SqlitePool,
    c: &ToolContext,
    origin: &TaskOrigin,
    request: Option<&str>,
    files: &[String],
) -> Result<()> {
    let mut db = pool.acquire().await?;
    super::authorize(&mut db, c, origin, request, files).await
}

fn operator() -> ToolContext {
    ToolContext {
        actor_id: "luna".into(),
        actor_is_main: true,
        turn: TurnAuthority::Operator,
        desktop_turn: true,
        conversation_id: Some("chat".into()),
        ..Default::default()
    }
}

fn direct<'a>(paths: &'a [String], ctx: &'a ToolContext) -> Files<'a> {
    Files {
        paths,
        operator: Some((ctx, Some("DinoStudio-1228/Take.mp4 `Render-result.mp4`"))),
    }
}

const FILE: &str = "DinoStudio-1228/Take.mp4";
const SECOND: &str = "Render-result.mp4";

#[test]
fn a_quoted_path_never_grants_a_root_file_by_suffix() {
    let path = "Shots/My Take.mp4";
    for text in [
        r#"Review "Shots/My Take.mp4" please"#,
        "Check 'Shots/My Take.mp4'",
        "Check `Shots/My Take.mp4`",
        "Kiểm tra “Shots/My Take.mp4”.",
    ] {
        assert!(named(text, path));
        assert!(!named(text, "Take.mp4"));
        assert!(!named(text, "My Take.mp4"));
    }
    let link = space_file_link(PERSONAL_SPACE_ID, path);
    assert!(!named("Check Shots/My Take.mp4", "Take.mp4"));
    assert!(named(&format!("[clip]({link})"), path));
    assert!(!named(&format!("[clip]({link})"), "Take.mp4"));
    assert!(named("Check Take.mp4", "Take.mp4"));
}

fn task() -> NewTask {
    NewTask {
        origin: TaskOrigin {
            channel: "desktop".into(),
            conversation_id: "chat".into(),
            account_id: None,
            thread_id: None,
            reply_bot_id: "luna".into(),
            requester_id: "local".into(),
            source_message_id: "request".into(),
        },
        objective_key: "1".into(),
        goal: "Check the final cut".into(),
        assignee_bot_id: "luna".into(),
        space_id: None,
        due_at: None,
    }
}

async fn fixture() -> Result<TaskStore> {
    let pool = rushdino_common::test_db::memory_pool().await?;
    sqlx::query("INSERT INTO spaces(id,name,path) VALUES(?,'My Space','')")
        .bind(PERSONAL_SPACE_ID)
        .execute(&pool)
        .await?;
    sqlx::query("INSERT INTO space_local_grants(space_id,token_hash) VALUES(?,'grant')")
        .bind(PERSONAL_SPACE_ID)
        .execute(&pool)
        .await?;
    for path in [FILE, SECOND] {
        sqlx::query(
            "INSERT INTO space_local_entries(space_id,local_id,path,kind,size,modified_at)
            VALUES(?1,?2,?2,'video',40,'v1')",
        )
        .bind(PERSONAL_SPACE_ID)
        .bind(path)
        .execute(&pool)
        .await?;
    }
    Ok(TaskStore::new(Arc::new(pool)))
}

#[tokio::test]
async fn only_verified_operator_references_or_same_chat_receipts_can_grant_files() {
    let store = fixture().await.unwrap();
    let pool = store.pool.as_ref();
    let mut ctx = ToolContext {
        actor_id: "luna".into(),
        actor_is_main: true,
        turn: TurnAuthority::Operator,
        desktop_turn: true,
        conversation_id: Some("chat".into()),
        ..Default::default()
    };
    let origin = task().origin;
    let files = [FILE.into()];
    authorize(
        pool,
        &ctx,
        &origin,
        Some("dựng clip DinoStudio-1228/Take.mp4"),
        &files,
    )
    .await
    .unwrap();
    for text in [
        "which cut?",
        "dựng clip Take.mp4 trong DinoStudio-1228",
        "Other/DinoStudio-1228/Take.mp4",
        "> DinoStudio-1228/Take.mp4",
        "DinoStudio-1228/Take.mp4.tmp",
    ] {
        assert!(authorize(pool, &ctx, &origin, Some(text), &files)
            .await
            .is_err());
    }
    sqlx::query("INSERT INTO space_local_jobs(id,space_id,operation_id,local_id,path,size,modified_at,grant_hash,state,result,kind,actor,conversation)
        VALUES('result',?1,'render','project','preview.rdvideo',40,'v1','grant','completed',?2,'render','luna','other'),
              ('source',?1,'frames',?3,?3,40,'v1','grant','completed','read:123','frames','luna','chat')")
        .bind(PERSONAL_SPACE_ID).bind(SECOND).bind(FILE).execute(pool).await.unwrap();
    let both = [FILE.into(), SECOND.into()];
    let request = Some("which cut is better?");
    authorize(pool, &ctx, &origin, request, &files)
        .await
        .unwrap();
    assert!(authorize(pool, &ctx, &origin, request, &both)
        .await
        .is_err());
    sqlx::query("UPDATE space_local_jobs SET conversation='chat'")
        .execute(pool)
        .await
        .unwrap();
    assert!(authorize(pool, &ctx, &origin, request, &both)
        .await
        .is_err());
    sqlx::query("UPDATE space_local_jobs SET kind='verify',path=?1,local_id=?1,result='read:verified' WHERE id='result'")
        .bind(SECOND).execute(pool).await.unwrap();
    authorize(pool, &ctx, &origin, request, &both)
        .await
        .unwrap();
    let scope = Files {
        paths: &both,
        operator: Some((&ctx, request)),
    };
    sqlx::query("UPDATE space_local_entries SET size=99 WHERE path=?")
        .bind(SECOND)
        .execute(pool)
        .await
        .unwrap();
    assert!(store
        .create_task_with_files(task(), scope, None)
        .await
        .is_err());
    sqlx::query("UPDATE space_local_entries SET size=40 WHERE path=?")
        .bind(SECOND)
        .execute(pool)
        .await
        .unwrap();
    let mut peer = origin.clone();
    peer.conversation_id = crate::operator_chat::home_id("luna");
    let peer_ctx = ToolContext {
        actor_is_main: false,
        turn: TurnAuthority::Operator,
        operator_chat_id: Some(peer.conversation_id.clone()),
        ..ctx.clone()
    };
    authorize(pool, &peer_ctx, &peer, request, &both)
        .await
        .unwrap();
    sqlx::query("UPDATE space_local_jobs SET actor='someone-else'")
        .execute(pool)
        .await
        .unwrap();
    assert!(authorize(pool, &ctx, &origin, request, &both)
        .await
        .is_err());
    ctx.channel_receipt_id = Some("outside".into());
    assert!(authorize(pool, &ctx, &origin, Some(FILE), &files)
        .await
        .is_err());
}

struct Fake(&'static str);

#[async_trait::async_trait]
impl Tool for Fake {
    fn name(&self) -> &str {
        self.0
    }
    fn description(&self) -> &str {
        self.0
    }
    fn parameters(&self) -> Value {
        match self.0 {
            // Real server argument types live downstream. Exercise narrowing with
            // the catalog's named actions and a field unavailable to task workers.
            "video" | "space" => {
                let spec = if self.0 == "video" {
                    &crate::tool_catalog::VIDEO
                } else {
                    &crate::tool_catalog::SPACE
                };
                let (_, labels) = spec
                    .choices
                    .iter()
                    .find(|(path, _)| *path == "action")
                    .unwrap();
                let options: Vec<_> = labels.iter().map(|(key, _)| json!({"const":key})).collect();
                json!({"properties":{"action":{"oneOf":options},"segments":{}}})
            }
            _ => json!({}),
        }
    }
    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::server_core(self.0, ToolCategory::Registered)
    }
    fn allows_read_only(&self, _: &Value) -> bool {
        true
    }
    async fn execute_with_context(&self, _: &ToolContext, _: Value) -> Result<String> {
        unreachable!("only tool_search executes")
    }
}

fn invocation(store: &TaskStore, lease: &TaskLease) -> ToolInvocation {
    ToolInvocation {
        call_id: "call".into(),
        tool_name: "video".into(),
        arguments: json!({"action":"look","path":FILE}),
        context: ToolContext {
            actor_id: lease.task.assignee_bot_id.clone(),
            conversation_id: Some(lease.task.execution_conversation_id.clone()),
            run_id: lease.task.run_id.clone(),
            run_pool: Some(store.pool.clone()),
            trigger: crate::runtime_context::RunTrigger::Task,
            turn: TurnAuthority::Background,
            ..Default::default()
        },
    }
}

#[tokio::test]
async fn scoped_discovery_offers_only_assigned_read_actions_without_other_devices_or_writes() {
    let store = fixture().await.unwrap();
    let task = store
        .create_task_with_files(task(), direct(&[FILE.into()], &operator()), Some("Review"))
        .await
        .unwrap();
    let lease = store.claim(&task.task_id, 1).await.unwrap().unwrap();
    let ctx = invocation(&store, &lease).context;
    let registry = Arc::new(ToolRegistry::new());
    let base = SessionToolContext::with_external(Vec::new(), registry.clone());
    for name in [
        "tasks",
        "manage_bots",
        "video",
        "space",
        "bash",
        "memory",
        "send_user",
        "web_fetch",
    ] {
        registry.register(Fake(name));
    }
    let session = base.for_task(task_tools(&store.pool, &task).await.unwrap());
    let (registry, mut turn) = session.for_turn(&registry);
    let menu = context_tools::prepare(&mut turn, &ctx, &registry, true).await;
    assert_eq!(
        menu.definitions()
            .iter()
            .map(|d| d.name.as_str())
            .collect::<Vec<_>>(),
        ["manage_bots", "tasks", "tool_search"]
    );
    assert!(registry.get("web_fetch").is_none());
    assert!(registry.get("bash").is_none());
    let search = registry.get("tool_search").unwrap();
    let listing = search
        .execute_with_context(&ctx, json!({"query":"*"}))
        .await
        .unwrap();
    let listing: Value = serde_json::from_str(&listing).unwrap();
    assert_eq!(listing, json!({"available":["space","video"]}));
    for (name, actions) in [("video", VIDEO), ("space", SPACE)] {
        search
            .execute_with_context(&ctx, json!({"query":name}))
            .await
            .unwrap();
        let def = menu
            .definitions()
            .into_iter()
            .find(|d| d.name == name)
            .unwrap();
        let variants = def.parameters["properties"]["action"]["oneOf"]
            .as_array()
            .unwrap();
        assert_eq!(variants.len(), actions.len());
        assert!(variants
            .iter()
            .all(|v| actions.contains(&v["const"].as_str().unwrap())));
        assert!(def.parameters["properties"].get("segments").is_none());
    }
}

#[tokio::test]
async fn task_dispatch_pins_revision_lease_and_child_subset() {
    let store = fixture().await.unwrap();
    let files = [FILE.into()];
    let root = store
        .create_task_with_files(task(), direct(&files, &operator()), None)
        .await
        .unwrap();
    assert!(store
        .create_task_with_files(task(), direct(&[SECOND.into()], &operator()), None)
        .await
        .is_err());
    let lease = store.claim(&root.task_id, 1).await.unwrap().unwrap();
    assert!(store
        .create_child_with_files(&lease, "1", "other", "luna", &[SECOND.into()], None)
        .await
        .is_err());
    let child = store
        .create_child_with_files(&lease, "1", "assess", "luna", &files, None)
        .await
        .unwrap();
    assert_eq!(child.files, files);
    let other = store
        .create_child(&lease, "2", "summarize", "luna")
        .await
        .unwrap();
    assert!(other.files.is_empty());
    assert!(!task_tools(&store.pool, &other)
        .await
        .unwrap()
        .contains(&"web_search"));
    let mut call = invocation(&store, &lease);
    let video = Fake("video");
    assert!(!allows(&Fake("web_fetch"), &call).await);
    call.arguments = json!({"action":"create"});
    assert!(!allows(&Fake("manage_bots"), &call).await);
    call.arguments = json!({"action":"search"});
    assert!(allows(&Fake("manage_bots"), &call).await);
    assert!(allows(&Fake("tool_search"), &call).await);
    for action in VIDEO {
        call.arguments = json!({"action":action,"path":FILE});
        assert!(crate::action_review::check_scope(&video, &call)
            .await
            .is_ok());
    }
    for (name, action, path) in [
        ("video", "look", SECOND),
        ("video", "verify", "../Take.mp4"),
        ("video", "render", FILE),
        ("video", "cut", FILE),
        ("video", "extract_audio", FILE),
        ("video", "retouch", FILE),
        ("space", "list", FILE),
        ("space", "write_file", FILE),
        ("space", "local_job_status", FILE),
    ] {
        call.tool_name = name.into();
        call.arguments = json!({"action":action,"path":path});
        assert!(crate::action_review::check_scope(&Fake(name), &call)
            .await
            .is_err());
    }
    let call = invocation(&store, &lease);
    sqlx::query("UPDATE space_local_entries SET modified_at='v2'")
        .execute(&*store.pool)
        .await
        .unwrap();
    assert!(!allows(&video, &call).await);
    assert!(store
        .create_child_with_files(&lease, "3", "new version", "luna", &files, None)
        .await
        .is_err());
    sqlx::query("UPDATE space_local_entries SET modified_at='v1'")
        .execute(&*store.pool)
        .await
        .unwrap();
    assert!(allows(&video, &call).await);
    let revised = store.revise(&root.task_id, 1, "new goal").await.unwrap();
    assert!(revised.files.is_empty());
    assert!(!allows(&video, &call).await);
}

#[tokio::test]
async fn coordinator_can_create_only_its_reserved_output_without_tool_search() {
    let (store, lease) = delivery_file::tests::coordinator().await.unwrap();
    let path = store
        .handoff(&lease.task)
        .await
        .unwrap()
        .unwrap()
        .delivery_path
        .unwrap();
    let mut call = invocation(&store, &lease);
    call.context.trigger = crate::runtime_context::RunTrigger::TaskCoordinator;
    call.tool_name = "space".into();
    let allowed = task_tools(&store.pool, &lease.task).await.unwrap();
    assert_eq!(allowed, ["tasks", "space"]);
    let registry = Arc::new(ToolRegistry::new());
    let base = SessionToolContext::with_external(Vec::new(), registry.clone());
    for name in ["space", "tasks", "web_search", "manage_bots"] {
        registry.register(Fake(name));
    }
    let (registry, mut turn) = base.for_task(allowed).for_turn(&registry);
    let menu = context_tools::prepare(&mut turn, &call.context, &registry, true).await;
    let defs = menu.definitions();
    let artifact = defs.iter().find(|d| d.name == "space").unwrap();
    assert!(artifact.description.contains(".md") && !artifact.description.contains(".html"));
    assert!(!defs.iter().any(|d| d.name == "tool_search"));
    for (args, permit) in [
        (
            json!({"action":"create_artifact","path":path,"content":"draft"}),
            true,
        ),
        (
            json!({"action":"create_artifact","path":path,"content":"   "}),
            false,
        ),
        (
            json!({"action":"create_artifact","path":"wrong.md","content":"draft"}),
            false,
        ),
        (
            json!({"path":path,"content":"draft","action":"write_file"}),
            false,
        ),
    ] {
        call.arguments = args;
        assert_eq!(allows(&Fake("space"), &call).await, permit);
    }
    call.tool_name = "space".into();
    assert!(!allows(&Fake("space"), &call).await);
}

#[tokio::test]
async fn private_inputs_also_restrict_network_for_referencing_tasks() {
    let store = fixture().await.unwrap();
    let private = store
        .create_task_with_files(task(), direct(&[FILE.into()], &operator()), None)
        .await
        .unwrap();
    let mut other = task();
    other.objective_key = "referencing".into();
    let reader = store
        .create_task_with_files(
            other,
            Files::default(),
            TaskSpec {
                reference_ids: &[private.task_id],
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(!task_tools(&store.pool, &reader)
        .await
        .unwrap()
        .contains(&"web_fetch"));
}

#[tokio::test]
async fn mixed_artifact_and_source_grants_preserve_reference_tools() {
    let store = fixture().await.unwrap();
    let task = store
        .create_task_with_files(task(), direct(&[FILE.into()], &operator()), Some("Review"))
        .await
        .unwrap();
    sqlx::query("INSERT INTO task_artifact_access (task_id,revision,path,region,local_id,grant_hash) VALUES (?,?, 'summary.md','','','grant')")
        .bind(&task.task_id).bind(task.revision).execute(store.pool.as_ref()).await.unwrap();
    let tools = task_tools(&store.pool, &task).await.unwrap();
    for name in ["space", "documents", "canvas", "music", "video"] {
        assert!(tools.contains(&name), "{name}");
    }
    assert!(!tools.contains(&"web_fetch"));
    assert!(!tools.contains(&"bash"));
}
