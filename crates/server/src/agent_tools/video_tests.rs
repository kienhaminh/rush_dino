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
        let store = crate::spaces::SpaceStore::new(pool.clone(), home.path().to_owned());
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
            tool: VideoTool::new(pool, None),
            space,
            home,
        }
    }

    async fn device(&self, body: Value) -> Value {
        local_jobs::handle_for_test(self.tool.pool.as_ref(), &self.space, body)
            .await
            .unwrap()
    }

    /// Does the next job the way the desktop would, and gives back what it was asked.
    async fn answer(&self, result: &str, more: Value) -> Value {
        let job = tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                let claim = json!({
                    "action":"claim","token":"device-token","botAccess":true,
                    "supportsCreate":true,"supportsVideo":true,"supportsVideoEditing":true
                });
                let job = self.device(claim).await["job"].clone();
                if !job.is_null() {
                    break job;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("no video job became available to the device");
        let result = if result == "rendered" {
            format!("Render-{}.mp4", job["id"].as_str().unwrap())
        } else {
            result.to_owned()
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
        actor_id: "main".into(),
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
    assert!(failed.get("link").is_none());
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

#[tokio::test]
async fn a_cut_is_a_new_project_with_ordered_source_intervals_and_a_single_write() {
    let desk = Desk::new().await;
    let ctx = chat();
    let segments =
        json!([{"path":"talk.mp4","from":3.0,"speed":2.0,"zoom":1.1},{"path":"talk.mp4","to":2.0}]);
    let captions = json!([{"from":0.0,"to":1.0,"text":"Xin chào"}]);
    let titles = json!([{"from":0.0,"to":0.8,"text":"An opening"}]);
    let args = json!({"action":"cut","path":"new.rdvideo","segments":segments,"captions":captions,"titles":titles,"aspect":"square","operation_id":"make"});
    assert!(!desk.tool.allows_read_only(&args));
    assert!(!desk.tool.concurrency_safe_for_args(&args));
    assert!(desk.tool.blocks_provisional_routine(&args));
    let background = ToolContext {
        turn: rushdino_agent::caller::TurnAuthority::Background,
        ..chat()
    };
    assert!(desk.call(&background, args.clone()).await.is_err());
    for bad in [
        json!({"path":"cut.rdvideo"}),
        json!({"path":"talk.mp4"}),
        json!({"segments":[]}),
        json!({"segments":[{"path":"talk.mp4","zoom":1.5}]}),
        json!({"segments":[{"path":"talk.mp4","to":1,"speed":2}]}),
        json!({"titles":[{"from":0,"to":0.01,"text":"No frame"}]}),
        json!({"segments":[{"path":"../talk.mp4"}]}),
        json!({"segments":[{"path":"talk.mp4","from":2,"to":2}]}),
        json!({"segments":[{"path":"talk.mp4","speed":0}]}),
        json!({"segments":[{"path":"cut.rdvideo"}]}),
        json!({"to":1}),
    ] {
        let mut call = args.clone();
        call.as_object_mut()
            .unwrap()
            .extend(bad.as_object().unwrap().clone());
        assert!(desk.call(&ctx, call).await.is_err(), "{bad}");
    }
    let (result, job) = tokio::join!(
        desk.call(&ctx, args.clone()),
        desk.answer("new.rdvideo", json!({}))
    );
    let result = result.unwrap();
    assert_eq!(
        job["cut"],
        json!({"segments":segments,"aspect":"square","captions":captions,"titles":titles})
    );
    assert_eq!(result["result"], "new.rdvideo");
    assert_eq!(
        result["link"],
        format!("rushdino://space/{}/new.rdvideo", desk.space)
    );
    assert_eq!(result, desk.call(&ctx, args.clone()).await.unwrap());
    let mut changed = args;
    changed["segments"][0]["speed"] = json!(1.0);
    assert!(desk.call(&ctx, changed).await.is_err());
}

#[test]
fn report_duration_rounds_once_before_converting_to_minutes_and_hours() {
    assert_eq!(duration_clock(747.805), "12:28");
    assert_eq!(duration_clock(260.867), "04:21");
    assert_eq!(duration_clock(59.98), "01:00");
    assert_eq!(duration_clock(3599.99), "01:00:00");
    assert_eq!(duration_clock(3665.2), "01:01:05");
}

#[tokio::test]
async fn verify_reports_the_actual_interval_and_only_continues_until_the_requested_end() {
    let desk = Desk::new().await;
    let ctx = chat();
    let args = json!({"action":"verify","path":"talk.mp4"});
    assert!(desk.tool.allows_read_only(&args));
    assert!(desk.tool.concurrency_safe_for_args(&args));
    assert!(!desk.tool.blocks_provisional_routine(&args));
    for bad in [
        json!({"action":"verify","path":"cut.rdvideo"}),
        json!({"action":"verify","path":"talk.mp4","from":5,"to":3}),
    ] {
        assert!(desk.call(&ctx, bad).await.is_err());
    }
    let event = json!({"kind":"silence","from":4.25,"to":6.0});
    let scan = json!({"scan":{
        "width":640,"height":360,"seconds":300.0,"from":0.0,"to":180.0,"sound":true,
        "videoCodec":"h264","audioCodec":"aac","audioSeconds":299.99,"fps":30.0,
        "framesDecoded":5400,"events":[event],"truncated":false
    }});
    let (result, job) = tokio::join!(desk.call(&ctx, args), desk.answer("decoded", scan.clone()));
    assert_eq!(job["kind"], "verify");
    let result = result.unwrap();
    assert_eq!(result["next_from"], 180.0);
    assert_eq!(result["duration_clock"], "05:00");
    assert_eq!(result["frames_decoded"], 5400);
    assert_eq!(result["audio_codec"], "aac");
    assert_eq!(result["events"][0], event);
    assert!(ctx.tool_image.as_ref().unwrap().get().is_none());
    let args = json!({"action":"verify","path":"talk.mp4","to":180});
    let (result, _) = tokio::join!(desk.call(&ctx, args), desk.answer("decoded", scan));
    assert!(result.unwrap().get("next_from").is_none());
}

#[tokio::test]
async fn speech_actions_validate_windows_and_keep_cut_joins_on_output_frames() {
    let desk = Desk::new().await;
    let ctx = chat();
    for action in [
        "listen_audio",
        "review_joins",
        "transcribe_words",
        "inspect_audio",
    ] {
        let args = json!({"action":action,"path":"talk.mp4","from":10,"to":9});
        assert!(desk.tool.concurrency_safe_for_args(&args));
        assert!(desk.tool.allows_read_only(&args));
        assert!(!desk.tool.blocks_provisional_routine(&args));
        assert!(desk.call(&ctx, args).await.is_err());
    }
    for times in [
        json!([]),
        json!([0]),
        json!([7, 3]),
        json!([1, 1]),
        json!([1, 199]),
        json!([1, 2, 3, 4, 5, 6, 7]),
    ] {
        assert!(desk
            .call(
                &ctx,
                json!({"action":"review_joins","path":"talk.mp4","at":times})
            )
            .await
            .is_err());
    }
    let (made, _) = tokio::join!(
        desk.call(
            &ctx,
            json!({"action":"cut","path":"voice.rdvideo","segments":[
            {"path":"talk.mp4","from":1.01,"to":3.04,"speed":2.},
            {"path":"talk.mp4","from":7.,"to":7.51},
            {"path":"talk.mp4","from":8.}]})
        ),
        desk.answer("voice.rdvideo", json!({}))
    );
    let made = made.unwrap();
    assert_eq!(made["join_times"], json!([1.0, 1.5]));
    assert!(made.get("duration").is_none());
    assert!(made.get("duration_clock").is_none());
    let (made, _) = tokio::join!(
        desk.call(
            &ctx,
            json!({"action":"cut","path":"draft.rdvideo","segments":[
            {"path":"talk.mp4","from":1.01,"to":3.04,"speed":2.},
            {"path":"talk.mp4","from":7.,"to":7.51},
            {"path":"talk.mp4","from":9.,"to":11.}]})
        ),
        desk.answer("draft.rdvideo", json!({}))
    );
    let made = made.unwrap();
    assert_eq!(made["duration"], 3.5);
    assert_eq!(made["duration_clock"], "00:04");
    assert_eq!(
        made["review_windows"],
        json!([{"from":0.,"to":3.5,"at":[1.,1.5]}])
    );
}

#[test]
fn review_plan_covers_each_join_once_and_overlaps_between_groups() {
    for times in [
        (1..=49).map(|i| i as f64 * 4.).collect::<Vec<_>>(),
        vec![
            0.033, 0.066, 0.1, 2.3, 4., 179., 180., 181., 234., 904., 1201.,
        ],
    ] {
        let duration = times.last().unwrap() + 0.034;
        let pages = audio::review_windows(&times, duration);
        let mut reviewed = Vec::new();
        for page in &pages {
            let args: VideoArgs=serde_json::from_value(json!({"action":"review_joins","path":"done.mp4","from":page["from"],"to":page["to"],"at":page["at"]})).unwrap();
            let from = args.from.unwrap();
            let to = args.to.unwrap();
            let at = args.at.unwrap();
            assert!(!at.is_empty() && at.len() <= 6);
            assert!(from >= 0. && to <= duration && to - from <= 180.001);
            assert!(at.iter().all(|&time| time > from && time < to));
            reviewed.extend(at);
        }
        assert_eq!(reviewed, times);
        if duration < 200. {
            assert_eq!(pages[0]["from"], 0.);
            assert_eq!(pages.last().unwrap()["to"], duration);
            assert!(pages
                .windows(2)
                .all(|pair| pair[0]["to"].as_f64() > pair[1]["from"].as_f64()));
        }
    }
}

#[tokio::test]
async fn review_joins_attaches_both_sides_and_sound_without_logging_bytes() {
    use std::process::Command;
    let Ok(generated) = Command::new("ffmpeg")
        .args([
            "-loglevel",
            "error",
            "-nostdin",
            "-f",
            "lavfi",
            "-i",
            "anullsrc=r=24000:cl=mono",
            "-t",
            "2",
            "-b:a",
            "48k",
            "-f",
            "mp3",
            "pipe:1",
        ])
        .output()
    else {
        return;
    };
    assert!(generated.status.success());
    let mp3 = STANDARD.encode(&generated.stdout);
    let desk = Desk::new().await;
    let ctx = ToolContext {
        tool_audio: Some(Arc::default()),
        ..chat()
    };
    let mut jpeg = std::io::Cursor::new(Vec::new());
    image::RgbImage::new(32, 16)
        .write_to(&mut jpeg, image::ImageFormat::Jpeg)
        .unwrap();
    let image = STANDARD.encode(jpeg.into_inner());
    let args = json!({"action":"review_joins","path":"talk.mp4","at":[1.]});
    let sound = json!({"sound":{"audio":mp3,"from":0.,"to":2.,"seconds":2.}});
    let film = json!({"film":{"picture":image,"columns":2,"times":[0.84,1.16],"seconds":2.0,"width":320,"height":160,
                    "sound":true,"clips":[],"clipCount":0}});
    let (review, (heard, seen)) = tokio::join!(desk.call(&ctx, args.clone()), async {
        (
            desk.answer("heard", sound.clone()).await,
            desk.answer("seen", film).await,
        )
    });
    let review = review.unwrap();
    assert_eq!(heard["kind"], "sound");
    assert_eq!(seen["request"]["at"], json!([0.84, 1.16]));
    assert_eq!(review["picture"]["attached"], true);
    assert_eq!(review["audio"]["attached"], true);
    assert_eq!(review["analysis"]["joins"][0]["at"], 1.);
    assert!(!review.to_string().contains(&mp3));
    assert!(!review.to_string().contains(&image));
    assert!(ctx.tool_image.as_ref().unwrap().get().is_some());
    assert!(
        matches!(ctx.tool_audio.as_ref().unwrap().get(),Some(rushdino_common::models::UserAttachment::Audio{data,..}) if **data==generated.stdout)
    );
    let retry=desk.call(&chat(),json!({"action":"review_joins","path":"talk.mp4","at":[1.],"operation_id":review["operation_id"]})).await.unwrap();
    assert_eq!(retry["audio"]["attached"], false);
    assert_eq!(retry["result"], "measured");
    let ctx = ToolContext {
        tool_audio: Some(Arc::default()),
        ..chat()
    };
    let (levels, _) = tokio::join!(
        desk.call(
            &ctx,
            json!({"action":"inspect_audio","path":"talk.mp4","at":[1.0]})
        ),
        desk.answer("heard", sound)
    );
    assert!(levels.unwrap()["analysis"]["waveform_peak_dbfs"].is_array());
    assert!(ctx.tool_audio.as_ref().unwrap().get().is_none());
}

#[tokio::test]
async fn video_render_uses_the_linked_device_when_space_browser_is_disabled() {
    let desk = Desk::new().await;
    sqlx::query("INSERT INTO installed_plugins (id,name,version,enabled,manifest_json) VALUES ('space','Space','1',0,'{}')").execute(desk.tool.pool.as_ref()).await.unwrap();
    let ctx = chat();
    let args = json!({"action":"render","path":"cut.rdvideo"});
    let (saved, job) = tokio::join!(desk.call(&ctx, args), desk.answer("rendered", json!({})));
    let saved = saved.unwrap();
    assert_eq!(
        saved["result"],
        format!("Render-{}.mp4", job["id"].as_str().unwrap())
    );
    assert!(saved["result_link"].is_string());
}

#[tokio::test]
async fn standalone_video_links_respect_the_device_and_media_type() {
    use rushdino_widgets::links::space_file_link;
    let desk = Desk::new().await;
    let pool = desk.tool.pool.as_ref();
    sqlx::query("INSERT INTO installed_plugins (id,name,version,enabled,manifest_json) VALUES ('space','Space','1',0,'{}')").execute(pool).await.unwrap();
    for (id, path) in [
        ("other", "talk.mp4"),
        (&desk.space, "brief.pdf"),
        (&desk.space, "Draft.md"),
        (&desk.space, "Board.canvas/clip.mp4"),
        (&desk.space, "song.song"),
    ] {
        if id == desk.space {
            sqlx::query("INSERT INTO space_local_entries(space_id,local_id,path,kind,size,modified_at) VALUES (?,?,?,'other',10,'rev')")
              .bind(id).bind(path).bind(path).execute(pool).await.unwrap();
        }
        let link = space_file_link(id, path);
        assert!(
            desk.call(&chat(), json!({"action":"look","path":link}))
                .await
                .is_err(),
            "{link}"
        );
    }
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM space_local_jobs")
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(count, 0);
    let args = json!({"action":"render","path":space_file_link(&desk.space,"cut.rdvideo")});
    let ctx = chat();
    let (saved, job) = tokio::join!(desk.call(&ctx, args), desk.answer("rendered", json!({})));
    assert_eq!(job["path"], "cut.rdvideo");
    assert!(saved.unwrap()["result_link"].is_string());
}
