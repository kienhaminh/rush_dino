//! Videos looked at, listened to, split from their sound and retouched.
use super::{
    tests::{complete, request, space_with_device_grant, PAYLOADS},
    *,
};
use base64::Engine as _;

#[test]
fn only_active_renders_allow_longer_status_checks() {
    let active = json!({"kind":"render","state":"running"});
    assert_eq!(job_wait_budget(&active, 0), Duration::ZERO);
    assert_eq!(job_wait_budget(&active, 3000), Duration::from_secs(3));
    assert_eq!(job_wait_budget(&active, 45000), Duration::from_secs(45));
    assert_eq!(job_wait_budget(&active, u64::MAX), Duration::from_secs(60));
    for job in [
        json!({"kind":"render","state":"waiting_for_device"}),
        json!({"kind":"read","state":"running"}),
        json!({"kind":"look","state":"running"}),
    ] {
        assert_eq!(job_wait_budget(&job, u64::MAX), Duration::from_secs(10));
    }
}

async fn linked() -> (tempfile::TempDir, SqlitePool) {
    let temp = tempfile::tempdir().unwrap();
    let pool = space_with_device_grant(&temp).await;
    sqlx::query(
        "INSERT INTO space_local_entries(space_id,local_id,path,kind,size,modified_at) \
         VALUES ('s','talk','talk.mp4','footage',9000,'rev'), \
                ('s','cut','cut.rdvideo','video',900,'rev')",
    )
    .execute(&pool)
    .await
    .unwrap();
    (temp, pool)
}

async fn claim(pool: &SqlitePool, supports_video: bool) -> Value {
    let claim = Request {
        bot_access: true,
        supports_create: true,
        supports_look: true,
        supports_video,
        ..request("claim", None)
    };
    execute(pool, "s", claim).await.unwrap().0["job"].clone()
}

async fn ask(pool: &SqlitePool, path: &str, operation: &str, content: Content) -> Result<Value> {
    enqueue_content(pool, "s", path, operation, content, "bot", "chat").await
}

fn frames(at: Vec<f64>, frames: u32) -> Content {
    Content::Frames {
        at,
        frames,
        from: None,
        to: None,
    }
}

const SOUND: Content = Content::Sound {
    from: None,
    to: None,
};

fn film(picture: String) -> FilmLook {
    serde_json::from_value(json!({
        "picture": picture, "columns": 2, "times": [1.0, 3.0], "seconds": 4.0,
        "width": 1080, "height": 1920, "sound": true, "clipCount": 1,
        "clips": [{"clip": 1, "path": "talk.mp4", "from": 0.0, "to": 4.0, "retouch": {"smooth": 40.0}}],
    }))
    .unwrap()
}

#[tokio::test]
async fn frames_wait_for_a_device_that_reads_videos_and_stay_out_of_the_database() {
    let _payloads = PAYLOADS.lock().await;
    let (_temp, pool) = linked().await;
    assert!(ask(&pool, "talk.mp4", "many", frames(vec![], 13))
        .await
        .is_err());
    assert!(ask(&pool, "talk.mp4", "many", frames(vec![0.0; 13], 6))
        .await
        .is_err());
    ask(&pool, "talk.mp4", "see", frames(vec![1.0, 3.0], 6))
        .await
        .unwrap();
    // An app from before this waits for its update, and the bot is not told it failed.
    assert!(claim(&pool, false).await.is_null());
    let job = claim(&pool, true).await;
    assert_eq!(job["kind"], "frames");
    assert_eq!(job["request"]["at"], json!([1.0, 3.0]));
    let _ = execute(&pool, "s", request("renew", Some(&job)))
        .await
        .unwrap();
    assert!(complete(&pool, &job, "seen", |_| {}).await.is_err());
    let picture = base64::engine::general_purpose::STANDARD.encode(b"a sheet");
    assert!(complete(&pool, &job, "seen", |done| {
        done.film = Some(film("x".repeat(MAX_PICTURE_BYTES + 1)));
    })
    .await
    .is_err());
    complete(&pool, &job, "seen", |done| {
        done.film = Some(film(picture.clone()));
    })
    .await
    .unwrap();
    let seen = status_for(&pool, "s", "see", "bot", "chat").await.unwrap();
    assert_eq!(seen["result"], "seen");
    assert_eq!(seen["times"], json!([1.0, 3.0]));
    assert_eq!(seen["clips"][0]["retouch"]["smooth"], 40.0);
    assert!(!seen.to_string().contains(&picture));
    let sheet = brought_file(&pool, "s", "see").await.unwrap();
    assert_eq!(sheet.as_deref(), Some(b"a sheet".as_slice()));
    let kept: String = sqlx::query_scalar("SELECT result FROM space_local_jobs")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(kept.starts_with("read:") && !kept.contains(&picture));
}

#[tokio::test]
async fn what_was_said_takes_the_place_of_the_sound() {
    let _payloads = PAYLOADS.lock().await;
    let (_temp, pool) = linked().await;
    assert!(ask(&pool, "cut.rdvideo", "take", Content::Extract)
        .await
        .is_err());
    ask(&pool, "talk.mp4", "hear", SOUND).await.unwrap();
    let job = claim(&pool, true).await;
    complete(&pool, &job, "heard", |done| {
        done.sound = Some(SoundPart {
            audio: base64::engine::general_purpose::STANDARD.encode(b"mp3"),
            from: 0.0,
            to: 180.0,
            seconds: 300.0,
        });
    })
    .await
    .unwrap();
    let heard = status_for(&pool, "s", "hear", "bot", "chat").await.unwrap();
    assert_eq!(
        (&heard["result"], &heard["to"]),
        (&json!("heard"), &json!(180.0))
    );
    assert!(heard.get("audio").is_none());
    let sound = brought_file(&pool, "s", "hear").await.unwrap();
    assert_eq!(sound.as_deref(), Some(b"mp3".as_slice()));
    keep_transcript(&pool, "s", "hear", "text:Hello")
        .await
        .unwrap();
    let said = status_for(&pool, "s", "hear", "bot", "chat").await.unwrap();
    assert_eq!(
        (&said["result"], &said["to"]),
        (&json!("text:Hello"), &json!(180.0))
    );
    assert!(brought_file(&pool, "s", "hear").await.unwrap().is_none());
}

#[tokio::test]
async fn timeline_sound_is_a_scoped_read_not_an_export() {
    let (_temp, pool) = linked().await;
    let listen = |from, to| Content::Sound {
        from: Some(from),
        to: Some(to),
    };
    assert!(ask(&pool, "cut.rdvideo", "bad", listen(4., 3.))
        .await
        .is_err());
    ask(&pool, "cut.rdvideo", "draft", listen(3., 5.))
        .await
        .unwrap();
    assert!(status_for(&pool, "s", "draft", "bot", "elsewhere")
        .await
        .is_err());
    let job = claim(&pool, true).await;
    assert_eq!(job["path"], "cut.rdvideo");
    assert_eq!(job["kind"], "sound");
    assert!(ask(
        &pool,
        "cut.rdvideo",
        "decode",
        Content::Verify {
            from: None,
            to: None
        }
    )
    .await
    .is_err());
}

#[tokio::test]
async fn the_sound_file_a_device_reports_is_the_one_beside_the_video() {
    let _payloads = PAYLOADS.lock().await;
    let (_temp, pool) = linked().await;
    ask(&pool, "talk.mp4", "take", Content::Extract)
        .await
        .unwrap();
    assert!(claim(&pool, false).await.is_null());
    let job = claim(&pool, true).await;
    assert!(complete(&pool, &job, "notes.md", |_| {}).await.is_err());
    complete(&pool, &job, "talk.m4a", |done| {
        done.entry = Some(CompletedEntry {
            id: Uuid::new_v4().to_string(),
            path: "talk.m4a".into(),
            kind: super::super::kinds::kind_of("talk.m4a"),
            size: Some(10),
            modified_at: Some("2026-12-23T02:00:00Z".into()),
        });
    })
    .await
    .unwrap();
    let listed: i64 =
        sqlx::query_scalar("SELECT count(*) FROM space_local_entries WHERE path='talk.m4a'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(listed, 1);
}

#[tokio::test]
async fn retouch_reaches_only_a_project_and_a_device_that_knows_it() {
    let _payloads = PAYLOADS.lock().await;
    let (_temp, pool) = linked().await;
    let set = |path: &'static str| {
        let levels = json!({"smooth": 40.0}).as_object().unwrap().clone();
        let change = Creation::Retouch {
            clip: Some(0),
            levels,
        };
        enqueue_create(&pool, "s", path, "set", change, "bot", "chat")
    };
    for wrong in ["talk.mp4", "missing.rdvideo", "App.canvas/cut.rdvideo"] {
        assert!(set(wrong).await.is_err(), "{wrong}");
    }
    let asked = set("cut.rdvideo").await.unwrap();
    assert!(claim(&pool, false).await.is_null());
    let job = claim(&pool, true).await;
    assert_eq!(job["id"], asked["id"]);
    assert_eq!(
        job["retouch"],
        json!({"clip": 0, "levels": {"smooth": 40.0}})
    );
    complete(&pool, &job, "cut.rdvideo", |_| {}).await.unwrap();
    assert!(payload(job["id"].as_str().unwrap()).is_none());

    // Amounts lost from memory are never handed over as an empty change.
    sqlx::query("DELETE FROM space_local_jobs")
        .execute(&pool)
        .await
        .unwrap();
    let asked = set("cut.rdvideo").await.unwrap();
    forget(asked["id"].as_str().unwrap());
    assert!(claim(&pool, true).await.is_null());
    let lost = status_for(&pool, "s", "set", "bot", "chat").await.unwrap();
    assert_eq!(lost["state"], "invalidated");
}

#[tokio::test]
async fn a_new_device_must_account_for_the_requested_frames_before_reporting_a_decode() {
    let _payloads = PAYLOADS.lock().await;
    let (_temp, pool) = linked().await;
    let check = Content::Verify {
        from: Some(2.0),
        to: Some(5.0),
    };
    ask(&pool, "talk.mp4", "scan", check).await.unwrap();
    assert!(claim(&pool, true).await.is_null());
    let claim = |access| Request {
        supports_video_editing: true,
        bot_access: access,
        ..request("claim", None)
    };
    assert!(execute(&pool, "s", claim(false)).await.unwrap().0["job"].is_null());
    let job = execute(&pool, "s", claim(true)).await.unwrap().0["job"].clone();
    assert_eq!(job["request"], json!({"from":2.0,"to":5.0}));
    let scan = json!({"from":2.0,"to":5.0,"seconds":8.0,"width":1920,"height":1080,
        "framesDecoded":90,"sound":false,"videoCodec":"h264","events":[],"truncated":false});
    for wrong in [
        json!({"framesDecoded":0}),
        json!({"from":0.0}),
        json!({"to":4.0}),
        json!({"events":[{"kind":"freeze","from":1.0,"to":3.0}]}),
        json!({"events":[{"kind":"silence","from":2.0,"to":4.0}]}),
    ] {
        let mut receipt = scan.clone();
        receipt
            .as_object_mut()
            .unwrap()
            .extend(wrong.as_object().unwrap().clone());
        assert!(
            complete(&pool, &job, "decoded", |done| done.scan =
                Some(serde_json::from_value(receipt).unwrap()))
            .await
            .is_err(),
            "{wrong}"
        );
    }
    complete(&pool, &job, "decoded", |done| {
        done.scan = Some(serde_json::from_value(scan).unwrap())
    })
    .await
    .unwrap();
    let done = status_for(&pool, "s", "scan", "bot", "chat").await.unwrap();
    assert_eq!(done["result"], "decoded");
    assert_eq!(done["framesDecoded"], 90);
    assert!(status_for(&pool, "s", "scan", "bot", "other")
        .await
        .is_err());
}

#[tokio::test]
async fn task_reads_require_the_same_live_run_and_revision_until_device_completion() {
    let _payloads = PAYLOADS.lock().await;
    let (_temp, pool) = linked().await;
    sqlx::query("INSERT INTO tasks(task_id,source_key,objective_key,origin,created_by,assignee_bot_id,execution_conversation_id,goal,status,run_id,lease_token,lease_expires_at)
        VALUES('t','key','1','{}','owner','bot','chat','review','in_progress','run','lease',unixepoch()+120)")
        .execute(&pool).await.unwrap();
    sqlx::query(
        "INSERT INTO task_file_access(task_id,path,local_id,size,modified_at,grant_hash)
        SELECT 't',path,local_id,size,modified_at,token_hash
        FROM space_local_entries JOIN space_local_grants USING(space_id) WHERE path='talk.mp4'",
    )
    .execute(&pool)
    .await
    .unwrap();
    let ctx = rushdino_agent::ToolContext {
        actor_id: "bot".into(),
        conversation_id: Some("chat".into()),
        trigger: rushdino_agent::runtime_context::RunTrigger::Task,
        run_id: Some("run".into()),
        turn: rushdino_agent::caller::TurnAuthority::Background,
        ..Default::default()
    };
    let enqueue_frames = |op| enqueue_for_turn(&pool, "s", "talk.mp4", op, frames(vec![], 2), &ctx);
    sqlx::query("UPDATE space_local_entries SET size=9001 WHERE path='talk.mp4'")
        .execute(&pool)
        .await
        .unwrap();
    assert!(enqueue_frames("wrong-revision").await.is_err());
    sqlx::query("UPDATE space_local_entries SET size=9000 WHERE path='talk.mp4'")
        .execute(&pool)
        .await
        .unwrap();
    enqueue_frames("queued").await.unwrap();
    sqlx::query("UPDATE tasks SET lease_expires_at=unixepoch()-1")
        .execute(&pool)
        .await
        .unwrap();
    assert!(claim(&pool, true).await.is_null());
    sqlx::query("UPDATE tasks SET lease_expires_at=unixepoch()+120")
        .execute(&pool)
        .await
        .unwrap();
    enqueue_frames("running").await.unwrap();
    let job = claim(&pool, true).await;
    assert_eq!(job["kind"], "frames");
    let _ = execute(&pool, "s", request("renew", Some(&job)))
        .await
        .unwrap();
    sqlx::query("UPDATE tasks SET lease_expires_at=unixepoch()-1")
        .execute(&pool)
        .await
        .unwrap();
    assert!(execute(&pool, "s", request("renew", Some(&job)))
        .await
        .is_err());
    assert!(complete(&pool, &job, "failed", |_| {}).await.is_err());
    sqlx::query("UPDATE tasks SET run_id='next',execution_conversation_id='other',lease_expires_at=unixepoch()+120")
        .execute(&pool).await.unwrap();
    assert!(enqueue_frames("old-run").await.is_err());
    assert!(execute(&pool, "s", request("renew", Some(&job)))
        .await
        .is_err());
    assert!(complete(&pool, &job, "failed", |_| {}).await.is_err());
    assert!(claim(&pool, true).await.is_null());
    let invalid: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM space_local_jobs WHERE state='invalidated'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(invalid, 2);
}
