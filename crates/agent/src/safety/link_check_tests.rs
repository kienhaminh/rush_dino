use super::*;

#[test]
fn normalize_links_rewrites_bare_paths_space_paths_and_spaces() {
    let runtime = Path::new("/Users/alice/.rushdino");
    let home = Path::new("/Users/alice");

    let text = concat!(
        "[Video](/Users/alice/Video/My Clip.mp4)\n",
        "[Home](~/Video/clip.mp4)\n",
        "[Doc](/Users/alice/.rushdino/space/reports/Q4 plan.md)\n",
        "[FileSpace](file:///Users/alice/.rushdino/space/notes/a%20b.md)\n",
        "[SpaceWithGap](rushdino://space/personal/notes/hello world.md)\n",
        "[Blocked](/etc/passwd)\n",
        "`[Code](/Users/alice/ignore.mp4)`\n",
        "```\n[Fence](/Users/alice/ignore.mp4)\n```\n",
        "![Img](/Users/alice/photo.png)\n",
    );

    let normalized = normalize_links(text, Some(runtime), Some(home));
    assert!(normalized.contains("[Video](file:///Users/alice/Video/My%20Clip.mp4)"));
    assert!(normalized.contains("[Home](file:///Users/alice/Video/clip.mp4)"));
    assert!(normalized.contains(&format!(
        "[Doc](rushdino://space/{PERSONAL_SPACE_ID}/reports%2FQ4%20plan.md)"
    )));
    assert!(normalized.contains(&format!(
        "[FileSpace](rushdino://space/{PERSONAL_SPACE_ID}/notes%2Fa%20b.md)"
    )));
    assert!(normalized.contains("[SpaceWithGap](rushdino://space/personal/notes/hello%20world.md)"));
    assert!(normalized.contains("[Blocked](/etc/passwd)"));
    assert!(normalized.contains("`[Code](/Users/alice/ignore.mp4)`"));
    assert!(normalized.contains("```\n[Fence](/Users/alice/ignore.mp4)\n```"));
    assert!(normalized.contains("![Img](/Users/alice/photo.png)"));
}

#[tokio::test]
async fn check_links_validates_space_source_and_local_disk() {
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    let home = tempfile::tempdir().unwrap();
    let space_dir = home.path().join("space");
    std::fs::create_dir_all(&space_dir).unwrap();
    let existing_local = home.path().join("clip.mp4");
    std::fs::write(&existing_local, b"mp4").unwrap();
    let existing_space = space_dir.join("notes.md");
    std::fs::write(&existing_space, b"hi").unwrap();

    sqlx::query("INSERT INTO spaces (id, name, path, managed) VALUES (?1, 'My Space', '', 1)")
        .bind(PERSONAL_SPACE_ID)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO space_local_catalogs (space_id, device_name, last_seen, truncated) VALUES (?1, 'Mac', '2026-01-01', 0)",
    )
    .bind(PERSONAL_SPACE_ID)
    .execute(&pool)
    .await
    .unwrap();
    let valid_source = "a".repeat(64);
    sqlx::query(
        "INSERT INTO context_sources (id, conversation_id, name, size, sha256, ready, updated_at) VALUES (?1, 'desktop', 'doc.pdf', 10, ?1, 1, 0)",
    )
    .bind(&valid_source)
    .execute(&pool)
    .await
    .unwrap();

    let missing_source = "b".repeat(64);
    let md = format!(
        "[ok-web](https://example.com) \
         [ok-space](rushdino://space/personal/notes.md) \
         [bad-space](rushdino://space/personal/missing.md) \
         [bad-escape](rushdino://space/personal/..%2Fsecret) \
         [ok-src](rushdino://source/{valid_source}) \
         [bad-src](rushdino://source/{missing_source}) \
         [ok-file](file://{}) \
         [bad-file](file://{}/nope.mp4) \
         [blocked](file:///etc/passwd) \
         [js](javascript:alert(1)) \
         `[in-code](file:///etc/passwd)`",
        existing_local.display(),
        home.path().display(),
    );

    let broken = check_links(&md, Some(&pool), Some(home.path()), true).await;
    let hrefs: Vec<&str> = broken.iter().map(|b| b.href.as_str()).collect();
    assert_eq!(
        hrefs,
        vec![
            "rushdino://space/personal/missing.md",
            "rushdino://space/personal/..%2Fsecret",
            &format!("rushdino://source/{missing_source}"),
            &format!("file://{}/nope.mp4", home.path().display()),
            "file:///etc/passwd",
            "javascript:alert(1)",
        ]
    );
}

#[tokio::test]
async fn check_ui_links_catches_broken_open_target() {
    for ui in [
        serde_json::json!({"blocks":[{"type":"button","label":"Open","action":{"open":"file:///etc/passwd"}}]}),
        serde_json::json!("blocks:\n  - type: button\n    label: Open\n    action:\n      open: file:///etc/passwd"),
    ] {
        let broken = check_ui_links(&ui, None, None, false).await;
        assert_eq!(broken.len(), 1);
        assert_eq!(broken[0].href, "file:///etc/passwd");
    }
}
