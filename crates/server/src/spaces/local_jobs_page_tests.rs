//! Long files read in parts, passages replaced in place, and pages looked at.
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
         VALUES ('s','page','plan.html','text',90000,'rev')",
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

async fn claim(pool: &SqlitePool, supports_look: bool) -> Value {
    let claim = Request {
        bot_access: true,
        supports_create: true,
        supports_look,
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

fn edit(old: &str, new: &str) -> TextEdit {
    TextEdit {
        old_text: old.into(),
        new_text: new.into(),
        replace_all: false,
    }
}

#[tokio::test]
async fn a_long_file_is_read_in_parts_that_say_where_they_stop() {
    let _payloads = PAYLOADS.lock().await;
    let (_temp, pool) = linked().await;
    let part = Content::Read {
        offset: 400,
        limit: Some(50),
    };
    enqueue_content(&pool, "s", "plan.html", "part", part.clone(), "bot", "chat")
        .await
        .unwrap();
    // The same request again is the same job; another part of the file is not.
    enqueue_content(&pool, "s", "plan.html", "part", part, "bot", "chat")
        .await
        .unwrap();
    assert!(enqueue_content(
        &pool,
        "s",
        "plan.html",
        "part",
        Content::READ,
        "bot",
        "chat"
    )
    .await
    .is_err());
    let job = claim(&pool, false).await;
    assert_eq!(job["request"], json!({"offset":400,"limit":50}));
    assert_eq!(job["actor"], "bot");
    complete(&pool, &job, "text:<p>part</p>", |done| {
        done.lines = Some(ReadLines {
            from: 401,
            to: 450,
            total: 1200,
        });
        done.values = Some("E2 = 12\n".into());
    })
    .await
    .unwrap();
    let read = status_for(&pool, "s", "part", "bot", "chat").await.unwrap();
    assert_eq!(read["result"], "text:<p>part</p>");
    assert_eq!(read["lines"], json!({"from":401,"to":450,"total":1200}));
    assert_eq!(read["values"], "E2 = 12\n");
    // Neither the text nor where it stops is kept on disk.
    let kept: String = sqlx::query_scalar("SELECT result FROM space_local_jobs")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(kept.starts_with("read:") && !kept.contains("part</p>"));
}

#[tokio::test]
async fn passages_reach_the_device_from_memory_and_a_miss_says_why() {
    let _payloads = PAYLOADS.lock().await;
    let (_temp, pool) = linked().await;
    let change = |edits| {
        enqueue_create(
            &pool,
            "s",
            "plan.html",
            "fix",
            Creation::Edits(edits),
            "bot",
            "chat",
        )
    };
    for bad in [vec![], vec![edit("", "x")], vec![edit("same", "same")]] {
        assert!(change(bad).await.is_err());
    }
    assert!(enqueue_create(
        &pool,
        "s",
        "missing.html",
        "new",
        Creation::Edits(vec![edit("a", "b")]),
        "bot",
        "chat"
    )
    .await
    .is_err());
    change(vec![edit("<h1>Old</h1>", "<h1>New</h1>")])
        .await
        .unwrap();
    let on_disk: String = sqlx::query_scalar(
        "SELECT local_id || request || COALESCE(result,'') FROM space_local_jobs",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(on_disk.starts_with("edit:") && !on_disk.contains("Old"));
    let job = claim(&pool, false).await;
    assert_eq!(job["edit"]["edits"][0]["new_text"], "<h1>New</h1>");
    assert!(job.get("write").is_none());
    complete(&pool, &job, "failed", |done| {
        done.reason = Some("old_text matches 2 times\n(at lines 3, 9)".into());
    })
    .await
    .unwrap();
    let failed = status_for(&pool, "s", "fix", "bot", "chat").await.unwrap();
    assert_eq!(failed["result"], "failed");
    assert_eq!(failed["reason"], "old_text matches 2 times (at lines 3, 9)");
    assert!(payload(job["id"].as_str().unwrap()).is_none());
}

#[tokio::test]
async fn a_look_goes_only_to_a_device_that_can_and_keeps_its_picture_out_of_the_text() {
    let _payloads = PAYLOADS.lock().await;
    let (_temp, pool) = linked().await;
    let look = Content::Look {
        width: 390,
        height: 844,
        top: 0,
    };
    assert!(
        enqueue_content(&pool, "s", "notes.md", "no", look.clone(), "bot", "chat")
            .await
            .is_err()
    );
    enqueue_content(&pool, "s", "plan.html", "see", look, "bot", "chat")
        .await
        .unwrap();
    assert!(claim(&pool, false).await.is_null());
    let job = claim(&pool, true).await;
    assert_eq!(job["request"], json!({"width":390,"height":844,"top":0}));
    assert!(complete(&pool, &job, "seen", |_| ()).await.is_err());
    let picture = base64::engine::general_purpose::STANDARD.encode(b"pixels");
    complete(&pool, &job, "seen", |done| {
        done.look = Some(PageLook {
            picture: picture.clone(),
            page_height: 2100,
            problems: vec!["ReferenceError: d3 is not defined\n(line 12)".into()],
        });
    })
    .await
    .unwrap();
    let seen = status_for(&pool, "s", "see", "bot", "chat").await.unwrap();
    assert_eq!(seen["result"], "seen");
    assert_eq!(seen["pageHeight"], 2100);
    assert_eq!(
        seen["problems"],
        json!(["ReferenceError: d3 is not defined (line 12)"])
    );
    assert!(!seen.to_string().contains(&picture));
    assert_eq!(
        brought_file(&pool, "s", "see").await.unwrap().as_deref(),
        Some(b"pixels".as_slice())
    );
    assert!(brought_file(&pool, "s", "other").await.unwrap().is_none());
}
