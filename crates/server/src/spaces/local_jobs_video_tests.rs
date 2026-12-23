//! Videos looked at, listened to, split from their sound and retouched.
use super::{
    tests::{request, PAYLOADS},
    *,
};
use base64::Engine as _;

async fn linked() -> (tempfile::TempDir, SqlitePool) {
    let temp = tempfile::tempdir().unwrap();
    let pool = rushdino_common::db::open_and_migrate(&temp.path().join("test.db"))
        .await
        .unwrap();
    for sql in [
        "INSERT INTO spaces(id,name,path) VALUES ('s','Space','/test')",
        "INSERT INTO space_local_entries(space_id,local_id,path,kind,size,modified_at) \
         VALUES ('s','talk','talk.mp4','footage',9000,'rev'), \
                ('s','cut','cut.rdvideo','video',900,'rev')",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    sqlx::query("INSERT INTO space_local_grants(space_id,token_hash) VALUES ('s',?)")
        .bind(rushdino_common::digest::sha256_hex("device-token"))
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

async fn complete(
    pool: &SqlitePool,
    job: &Value,
    result: &str,
    with: impl FnOnce(&mut Request),
) -> Result<()> {
    let mut done = request("complete", Some(job));
    done.result = Some(result.into());
    with(&mut done);
    execute(pool, "s", done).await.map(|_| ())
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
    // A project is made of other files, which have the sound.
    assert!(ask(&pool, "cut.rdvideo", "hear", SOUND).await.is_err());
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
