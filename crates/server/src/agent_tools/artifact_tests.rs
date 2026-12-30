use super::*;
use rushdino_agent::caller::TurnAuthority;
use rushdino_agent::runtime_context::RunTrigger;
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

fn args(path: &str) -> ArtifactArgs {
    ArtifactArgs {
        path: path.into(),
        content: "hello".into(),
    }
}

#[test]
fn validates_the_entire_request_before_creating_any_folders() {
    for path in [
        "../a.md",
        "sub//a.md",
        "secret/a.md",
        "a.canvas/test.md",
        "sub/.env",
        "d/a.pdf",
        "d/a.png",
        "d/a",
    ] {
        assert!(args(path).validate(false).is_err(), "{path}");
    }
    for path in ["d/a.csv", "a.html", "a.docx", "a.xlsx"] {
        assert!(args(path).validate(false).is_ok());
        assert!(args(path).validate(true).is_err());
    }
    assert!(args("d/a.md").validate(true).is_ok());
    assert!(serde_json::from_value::<super::super::spaces::SpaceArgs>(
        json!({"action":"create_artifact","path":"file.md","content":"x","overwrite":true})
    )
    .is_err());
}

#[tokio::test]
async fn nested_create_waits_for_desktop_and_only_links_a_verified_file() {
    let _payloads = local_jobs::PAYLOADS.lock().await;
    let temp = tempfile::tempdir().unwrap();
    let pool = Arc::new(
        rushdino_common::db::open_and_migrate(&temp.path().join("db"))
            .await
            .unwrap(),
    );
    let store = SpaceStore::new(pool.clone(), temp.path().to_owned());
    let space = store.personal().await.unwrap().id;
    sqlx::query("INSERT INTO space_local_grants(space_id,token_hash) VALUES (?,?)")
        .bind(&space)
        .bind(rushdino_common::digest::sha256_hex("token"))
        .execute(pool.as_ref())
        .await
        .unwrap();
    let tool = ArtifactTool::new(store);
    let ctx = ToolContext {
        actor_id: "writer".into(),
        conversation_id: Some("chat".into()),
        run_id: Some("direct".into()),
        desktop_turn: true,
        turn: TurnAuthority::Operator,
        trigger: RunTrigger::UserMessage,
        ..Default::default()
    };
    let path = "work/reports/my file.md";
    let device = async {
        for target in ["work", "work/reports", path] {
            let job = loop {
                let reply = local_jobs::handle_for_test(&pool,&space,json!({
                    "action":"claim","token":"token","botAccess":true,"supportsCreate":true,"supportsFiles":true
                })).await.unwrap();
                if !reply["job"].is_null() {
                    break reply["job"].clone();
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            };
            assert_eq!(job["path"], target);
            let file = target == path;
            if file {
                assert_eq!(job["write"]["content"], "hello");
                assert!(job["write"]["revision"].is_null());
            } else {
                assert_eq!(job["localId"], "folder");
            }
            local_jobs::handle_for_test(&pool,&space,json!({
                "action":"complete","token":"token","jobId":job["id"],"leaseId":job["leaseId"],"result":target,
                "entry":{"id":Uuid::new_v4().to_string(),"path":target,"modifiedAt":"2026-12-22T02:00:00Z",
                         "kind":if file {"doc"} else {"folder"},"size":file.then_some(5)}
            })).await.unwrap();
        }
    };
    let (receipt, ()) = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(tool.call(&ctx, args(path)), device)
    })
    .await
    .unwrap();
    assert_eq!(
        receipt.unwrap(),
        json!({"state":"completed","path":path,
        "link":format!("rushdino://space/{space}/work%2Freports%2Fmy%20file.md")})
    );
    assert!(tool.call(&ctx, args(path)).await.is_err());
    assert!(tool
        .call(&ctx, args("work/reports/MY FILE.md"))
        .await
        .is_err());
    let jobs: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM space_local_jobs")
        .fetch_one(pool.as_ref())
        .await
        .unwrap();
    assert_eq!(jobs, 3);
}
