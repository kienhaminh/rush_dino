use super::*;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use rushdino_common::db;

struct Desk {
    tool: VideoTool,
    space: String,
    home: tempfile::TempDir,
}

impl Desk {
    /// My Space with a video and a project, linked to a computer.
    async fn new() -> Self {
        let home = tempfile::tempdir().unwrap();
        let pool = Arc::new(
            db::open_and_migrate(&home.path().join("data.db"))
                .await
                .unwrap(),
        );
        let store = SpaceStore::new(pool.clone(), home.path().to_owned());
        let space = store.personal().await.unwrap().id;
        sqlx::query("INSERT INTO space_local_grants(space_id,token_hash) VALUES (?,?)")
            .bind(&space)
            .bind(rushdino_common::digest::sha256_hex("device-token"))
            .execute(pool.as_ref())
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO space_local_entries(space_id,local_id,path,kind,size,modified_at) \
             VALUES (?1,'v','talk.mp4','footage',10,'rev'),(?1,'p','cut.rdvideo','video',10,'rev')",
        )
        .bind(&space)
        .execute(pool.as_ref())
        .await
        .unwrap();
        Self {
            tool: VideoTool::new(store, None),
            space,
            home,
        }
    }

    async fn device(&self, body: Value) -> Value {
        local_jobs::handle_for_test(self.tool.store.pool(), &self.space, body)
            .await
            .unwrap()
    }

    /// Does the next job the way the desktop would, and gives back what it was asked.
    async fn answer(&self, result: &str, more: Value) -> Value {
        let job = loop {
            let claim = json!({
                "action":"claim","token":"device-token","botAccess":true,
                "supportsCreate":true,"supportsVideo":true
            });
            let job = self.device(claim).await["job"].clone();
            if !job.is_null() {
                break job;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        };
        let mut done = json!({
            "action":"complete","token":"device-token","jobId":job["id"],
            "leaseId":job["leaseId"],"result":result
        });
        done.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        self.device(done).await;
        job
    }

    async fn call(&self, ctx: &ToolContext, args: Value) -> Result<Value> {
        self.tool
            .call(ctx, serde_json::from_value(args).unwrap())
            .await
    }
}

fn chat() -> ToolContext {
    ToolContext {
        conversation_id: Some("c1".into()),
        tool_image: Some(Arc::default()),
        ..Default::default()
    }
}

#[tokio::test]
async fn a_bot_sees_frames_with_their_times_and_the_retouch_of_the_clips_in_them() {
    let desk = Desk::new().await;
    let ctx = chat();
    let mut jpeg = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(16, 8, image::Rgb([200, 30, 30]))
        .write_to(&mut jpeg, image::ImageFormat::Jpeg)
        .unwrap();
    let picture = STANDARD.encode(jpeg.into_inner());
    let film = json!({"film":{
        "picture":picture,"columns":3,"times":[0.5,1.5],"seconds":2.0,"width":1080,"height":1920,
        "sound":true,"clipCount":1,
        "clips":[{"clip":1,"path":"talk.mp4","from":0.0,"to":2.0,"retouch":{"darkCircles":35.0}}]
    }});
    let (seen, job) = tokio::join!(
        desk.call(&ctx, json!({"action":"look","path":"cut.rdvideo","to":2.0})),
        desk.answer("seen", film),
    );
    let seen = seen.unwrap();
    assert_eq!(
        job["request"],
        json!({"at":[],"frames":6,"from":null,"to":2.0})
    );
    assert_eq!(seen["times"], json!([0.5, 1.5]));
    assert_eq!(seen["clips"][0]["retouch"]["dark_circles"], 35.0);
    assert_eq!(seen["picture"]["attached"], true);
    assert!(!seen.to_string().contains(&picture));
    let shown = ctx.tool_image.as_ref().unwrap().get().unwrap();
    assert_eq!((shown.width, shown.height), (16, 8));

    // Without a view of pictures the bot is told that it has seen nothing.
    let blind = ToolContext {
        tool_image: None,
        ..chat()
    };
    let again = json!({
        "action":"look","path":"cut.rdvideo","to":2.0,"operation_id":seen["operation_id"]
    });
    let unseen = desk.call(&blind, again).await.unwrap();
    assert_eq!(unseen["picture"]["attached"], false);
}

#[tokio::test]
async fn speech_comes_back_as_data_and_is_not_paid_for_twice() {
    use axum::{routing::post, Json, Router};
    use std::sync::atomic::{AtomicUsize, Ordering};
    let mut desk = Desk::new().await;
    let asked = Arc::new(AtomicUsize::new(0));
    let count = asked.clone();
    let app = Router::new().route(
        "/generateContent",
        post(move || {
            count.fetch_add(1, Ordering::Relaxed);
            async { Json(json!({"candidates":[{"content":{"parts":[{"text":"Xin chào."}]}}]})) }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await });
    let (config, keys) = (
        desk.home.path().join("config.toml"),
        desk.home.path().join("credentials.toml"),
    );
    std::fs::write(&config, "").unwrap();
    std::fs::write(&keys, "gemini_api_key = \"test-key\"\n").unwrap();
    let service = AudioTranscriptionService::new(Arc::new(crate::config_store::ConfigStore::new(
        config, keys,
    )))
    .with_gemini_endpoint(format!("http://{address}/generateContent"));
    desk.tool.audio_transcriber = Some(Arc::new(service));

    let ctx = chat();
    let sound =
        json!({"sound":{"audio":STANDARD.encode(b"mp3"),"from":0.0,"to":180.0,"seconds":300.0}});
    let (said, _) = tokio::join!(
        desk.call(&ctx, json!({"action":"transcribe","path":"talk.mp4"})),
        desk.answer("heard", sound),
    );
    let said = said.unwrap();
    let text = said["result"].as_str().unwrap();
    assert!(text.starts_with("text:<outside-content source=\"space\""));
    assert!(text.contains("Xin chào."));
    assert_eq!(said["next_from"], 180.0);
    let again = json!({
        "action":"transcribe","path":"talk.mp4","operation_id":said["operation_id"]
    });
    let again = desk.call(&ctx, again).await.unwrap();
    assert!(again["result"].as_str().unwrap().contains("Xin chào."));
    assert_eq!(asked.load(Ordering::Relaxed), 1);
}

#[tokio::test]
async fn sound_without_a_way_to_write_it_down_says_so() {
    let desk = Desk::new().await;
    let ctx = chat();
    let sound =
        json!({"sound":{"audio":STANDARD.encode(b"mp3"),"from":0.0,"to":3.0,"seconds":3.0}});
    let (said, _) = tokio::join!(
        desk.call(&ctx, json!({"action":"transcribe","path":"talk.mp4"})),
        desk.answer("heard", sound),
    );
    let said = said.unwrap();
    assert!(said["reason"].as_str().unwrap().contains("transcription"));
    assert!(said.get("next_from").is_none());
}

#[tokio::test]
async fn a_saved_sound_has_a_link_and_a_failure_a_reason() {
    let desk = Desk::new().await;
    let ctx = chat();
    let take = || json!({"action":"extract_audio","path":"talk.mp4"});
    let (saved, _) = tokio::join!(desk.call(&ctx, take()), desk.answer("talk.m4a", json!({})));
    let link = format!("rushdino://space/{}/talk.m4a", desk.space);
    assert_eq!(saved.unwrap()["result_link"], link);
    let (failed, _) = tokio::join!(
        desk.call(&ctx, take()),
        desk.answer("failed", json!({"reason":"talk.m4a already exists"})),
    );
    let failed = failed.unwrap();
    assert_eq!(failed["reason"], "talk.m4a already exists");
    assert!(failed.get("result_link").is_none());
}

#[tokio::test]
async fn retouch_counts_clips_from_one_and_refuses_amounts_out_of_range() {
    let desk = Desk::new().await;
    let ctx = chat();
    let set = |clip: Value, levels: Value| json!({"action":"retouch","path":"cut.rdvideo","clip":clip,"levels":levels});
    for (clip, levels) in [
        (json!(0), json!({"smooth":40})),
        (json!(1), json!({})),
        (json!(1), json!({"smooth":140})),
        (json!(1), json!({"smile":-60})),
    ] {
        assert!(desk.call(&ctx, set(clip, levels)).await.is_err());
    }
    let (done, job) = tokio::join!(
        desk.call(&ctx, set(json!(2), json!({"smooth":40,"dark_circles":35}))),
        desk.answer("cut.rdvideo", json!({})),
    );
    assert_eq!(done.unwrap()["state"], "completed");
    assert_eq!(
        job["retouch"],
        json!({"clip":1,"levels":{"smooth":40.0,"darkCircles":35.0}})
    );
    let background = ToolContext {
        turn: rushdino_agent::caller::TurnAuthority::Background,
        ..chat()
    };
    let refused = desk
        .call(&background, set(json!(1), json!({"smooth":10})))
        .await;
    assert!(refused.is_err());
}
