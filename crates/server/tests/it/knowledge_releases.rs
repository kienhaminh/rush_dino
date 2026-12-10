use crate::support::tool_llm::ToolHarness;
use reqwest::Method;
use serde_json::json;
use std::{fs, path::Path};

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for e in fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let dest = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_tree(&e.path(), &dest);
        } else {
            fs::copy(e.path(), dest).unwrap();
        }
    }
}

#[tokio::test]
async fn okf_release_roundtrips_two_same_named_sources_and_rejects_changed_bytes() {
    let home = tempfile::tempdir().unwrap();
    let external = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let sample =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/research/examples/okf-context-hub");
    copy_tree(&sample, external.path());
    let root = external.path().canonicalize().unwrap();
    let pool = h.state.pool();
    sqlx::query("INSERT INTO spaces(id,name,path) VALUES ('sample','Test',?)")
        .bind(root.to_string_lossy().as_ref())
        .execute(pool.as_ref())
        .await
        .unwrap();
    let (status, r) = h
        .api
        .call(
            Method::POST,
            "/api/spaces/sample/knowledge/releases",
            Some(json!({})),
        )
        .await;
    assert!(status.is_success(), "{r}");
    assert_eq!(r["omitted"], 0);
    assert_eq!(r["pages"].as_object().unwrap().len(), 4);
    let id = r["id"].as_str().unwrap();
    let repeated = h
        .api
        .post("/api/spaces/sample/knowledge/releases", json!({}))
        .await;
    assert_eq!(
        repeated["id"], id,
        "unchanged release must be byte-identical"
    );
    let path = format!("/api/spaces/sample/knowledge/releases/{id}/download");
    let f = h.api.get_raw(&path).await;
    assert!(f.status().is_success());
    let bytes = f.bytes().await.unwrap();
    assert_eq!(rushdino_common::digest::sha256_hex(&bytes), id);
    let path = "/api/knowledge/import";
    let upload = |body: bytes::Bytes| {
        reqwest::Client::new()
            .post(format!("{}{path}", h.api.base))
            .header("content-type", "application/zip")
            .header("authorization", h.api.authorization("POST", path, &body))
            .body(body)
            .send()
    };
    let imported = upload(bytes.clone()).await.unwrap();
    let status = imported.status();
    let a: serde_json::Value = imported.json().await.unwrap();
    assert!(status.is_success(), "{a}");
    let b: serde_json::Value = upload(bytes.clone()).await.unwrap().json().await.unwrap();
    assert_eq!(a, b);
    let folder: String = sqlx::query_scalar("SELECT path FROM spaces WHERE id=?")
        .bind(a["spaceId"].as_str().unwrap())
        .fetch_one(pool.as_ref())
        .await
        .unwrap();
    // Simulate a process dying after the atomic rename, before either SQLite row committed.
    sqlx::query("DELETE FROM spaces WHERE id=?")
        .bind(a["spaceId"].as_str().unwrap())
        .execute(pool.as_ref())
        .await
        .unwrap();
    let recovered = upload(bytes.clone()).await.unwrap();
    assert!(recovered.status().is_success());
    assert_eq!(recovered.json::<serde_json::Value>().await.unwrap(), a);
    for path in [
        "references/lan-01/ngan-sach.csv",
        "references/lan-02/ngan-sach.csv",
        "bao-cao/du-toan-lan-02.md",
    ] {
        assert_eq!(
            fs::read(Path::new(&folder).join(path)).unwrap(),
            fs::read(root.join(path)).unwrap()
        );
    }
    // Execute an external OKF reference validator when provided by the test runner.
    if let Some(validator) = std::env::var_os("RUSHDINO_OKF_VALIDATOR") {
        assert!(std::process::Command::new("python3")
            .arg(validator)
            .arg("--strict")
            .arg(&folder)
            .status()
            .unwrap()
            .success());
    }
    fs::write(
        root.join("references/lan-02/ngan-sach.csv"),
        b"new working file",
    )
    .unwrap();
    let (_, new) = h
        .api
        .call(
            Method::POST,
            "/api/spaces/sample/knowledge/releases",
            Some(json!({})),
        )
        .await;
    let page_path = "bao-cao/du-toan-lan-02.md";
    let pinned = r["pages"][page_path].as_str().unwrap();
    let target = "references/lan-02/ngan-sach.csv";
    let reference_url=format!("/api/spaces/sample/knowledge/reference?path={page_path}&revision={pinned}&target={target}&release={id}");
    let resolved = h.api.get(&reference_url).await;
    let source_id = resolved["url"]
        .as_str()
        .unwrap()
        .strip_prefix("rushdino://source/")
        .unwrap();
    let original = h
        .api
        .get_raw(&format!("/api/context-hub/sources/{source_id}/pieces/0"))
        .await
        .bytes()
        .await
        .unwrap();
    assert_eq!(&original[..], fs::read(sample.join(target)).unwrap());
    let (missing, _) = h
        .api
        .call(
            Method::GET,
            &reference_url.replace(id, new["id"].as_str().unwrap()),
            None,
        )
        .await;
    assert!(!missing.is_success());
    assert!(new["omitted"].as_u64().unwrap() > 0);
    assert_eq!(
        h.api
            .get_raw(&format!(
                "/api/spaces/sample/knowledge/releases/{id}/download"
            ))
            .await
            .bytes()
            .await
            .unwrap(),
        bytes
    );
    h.stop().await;
}

#[tokio::test]
async fn reindex_resumes_and_review_follows_only_the_pinned_revision() {
    let home = tempfile::tempdir().unwrap();
    let external = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let content =
        "---\ntype: handbook\ntitle: Quy trình\nverified: imported\n---\nFirst version.\n";
    for n in 0..65 {
        fs::write(external.path().join(format!("page-{n:02}.md")), content).unwrap();
    }
    let space = h
        .api
        .post("/api/spaces", json!({"path":external.path()}))
        .await;
    let id = space["id"].as_str().unwrap();
    let index = format!("/api/spaces/{id}/knowledge/reindex");
    let first = h.api.post(&index, json!({})).await;
    assert_eq!(first["examined"], 64);
    assert_eq!(first["complete"], false);
    fs::write(external.path().join("a.md"), content).unwrap();
    let second = h.api.post(&index, json!({})).await;
    assert_eq!(second["complete"], true);
    assert_eq!(second["generation"], 1);
    assert_eq!(second["examined"], 1);
    h.api.post(&index, json!({})).await;
    let finished = h.api.post(&index, json!({})).await;
    assert_eq!(finished["generation"], 2);
    let pool = h.state.pool();
    let count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM knowledge_revisions WHERE space_id=?")
            .bind(id)
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
    assert_eq!(count, 66);
    let open = format!("/api/spaces/{id}/knowledge/open?path=a.md");
    let page = h.api.get(&open).await;
    assert!(page["reviewedAt"].is_null());
    assert_eq!(page["declaredVerification"], "imported");
    let old = page["revision"].as_str().unwrap();
    let verified = h
        .api
        .post(
            &format!("/api/spaces/{id}/knowledge/verify"),
            json!({"path":"a.md","revision":old}),
        )
        .await;
    assert!(verified["reviewedAt"].is_string());
    fs::write(
        external.path().join("a.md"),
        content.replace("First", "Second"),
    )
    .unwrap();
    let changed = h.api.get(&open).await;
    assert_ne!(changed["revision"], old);
    assert!(changed["reviewedAt"].is_null());
    let pinned = h.api.get(&format!("{open}&revision={old}")).await;
    assert_eq!(pinned["reviewedAt"], verified["reviewedAt"]);
    h.stop().await;
}

#[tokio::test]
async fn choosing_an_older_release_freezes_new_turns_and_reports_changed_paths() {
    let home = tempfile::tempdir().unwrap();
    let external = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let page = external.path().join("handbook.md");
    let original = "---\ntype: handbook\n---\nCode ALPHA.";
    fs::write(&page, original).unwrap();
    let created = h
        .api
        .post("/api/spaces", json!({"path":external.path()}))
        .await;
    let space = created["id"].as_str().unwrap();
    let releases = format!("/api/spaces/{space}/knowledge/releases");
    let select = format!("{releases}/selection");
    let a = h.api.post(&releases, json!({})).await;
    fs::write(&page, original.replace("ALPHA", "BETA")).unwrap();
    let b = h.api.post(&releases, json!({})).await;
    let history = h.api.get(&releases).await;
    assert_eq!(
        history["items"][0]["changes"]["updated"],
        json!(["handbook.md"])
    );
    let chat = h
        .api
        .post(
            &format!("/api/spaces/{space}/files/open"),
            json!({"path":"handbook.md"}),
        )
        .await;
    let chat = chat["file"]["conversationId"].as_str().unwrap();
    let pool = h.state.pool();
    let tool = h
        .state
        .engine()
        .unwrap()
        .tool_registry()
        .get("knowledge")
        .unwrap();
    h.api
        .post(&select, json!({"expected":null,"release":a["id"]}))
        .await;
    rushdino_agent::context_policy::for_turn(&pool, "wake-one", "main", chat, None)
        .await
        .unwrap();
    let (status, _) = h
        .api
        .call(
            Method::POST,
            &select,
            Some(json!({"expected":null,"release":b["id"]})),
        )
        .await;
    assert_eq!(status, reqwest::StatusCode::CONFLICT);
    h.api
        .post(&select, json!({"expected":a["id"],"release":b["id"]}))
        .await;
    rushdino_agent::context_policy::for_turn(&pool, "wake-two", "main", chat, None)
        .await
        .unwrap();
    for (event, expected, release) in [("wake-one", "ALPHA", &a), ("wake-two", "BETA", &b)] {
        let ctx = rushdino_agent::ToolContext {
            actor_id: "main".into(),
            workspace_fenced: true,
            workspace_override: Some(external.path().canonicalize().unwrap()),
            run_id: Some(event.into()),
            conversation_id: Some(chat.into()),
            ..Default::default()
        };
        let output = tool
            .execute_with_context(&ctx, json!({"action":"open","path":"handbook.md"}))
            .await
            .unwrap();
        let opened: serde_json::Value = serde_json::from_str(&output).unwrap();
        assert_eq!(opened["releaseId"], release["id"]);
        assert_eq!(opened["revision"], release["pages"]["handbook.md"]);
        assert!(opened["content"].as_str().unwrap().contains(expected));
        let output = tool
            .execute_with_context(&ctx, json!({"action":"search","query":expected}))
            .await
            .unwrap();
        let found: serde_json::Value = serde_json::from_str(&output).unwrap();
        assert_eq!(found["items"][0]["revision"], opened["revision"]);
    }
    h.stop().await;
}

#[tokio::test]
async fn a_signed_zip_with_media_larger_than_an_ordinary_http_request_imports() {
    use std::io::{Cursor, Write};
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    writer.start_file("index.md", options).unwrap();
    writer
        .write_all(b"---\nokf_version: '0.3'\n---\n# Mix")
        .unwrap();
    writer.start_file("references/mix.raw", options).unwrap();
    writer.write_all(&vec![7; 2 * 1024 * 1024 + 1]).unwrap();
    let bytes = writer.finish().unwrap().into_inner();
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let route = "/api/knowledge/import";
    let response = reqwest::Client::new()
        .post(format!("{}{route}", h.api.base))
        .header("authorization", h.api.authorization("POST", route, &bytes))
        .body(bytes)
        .send()
        .await
        .unwrap();
    let status = response.status();
    let value = response.json::<serde_json::Value>().await.unwrap();
    assert!(status.is_success(), "{value}");
    let id = value["spaceId"].as_str().unwrap();
    let imported = home
        .path()
        .join("space-files")
        .join(id)
        .join("references/mix.raw");
    assert_eq!(fs::metadata(imported).unwrap().len(), 2 * 1024 * 1024 + 1);
    h.stop().await;
}
