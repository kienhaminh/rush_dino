use std::collections::BTreeMap;
use std::path::Path;

use axum::{extract::Path as AxumPath, http::StatusCode, routing::get, Router};

use super::*;

fn catalog_skills_dir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../catalog/skills")
}

#[test]
fn manifest_matches_catalog_skills_and_bundled_paths() {
    let dir = catalog_skills_dir();
    let raw = std::fs::read_to_string(dir.join("manifest.json")).unwrap();
    let parsed: RemoteSkillManifest = serde_json::from_str(&raw).unwrap();

    let manifest_map: BTreeMap<String, String> = parsed
        .files
        .into_iter()
        .map(|entry| (entry.path, entry.sha256))
        .collect();
    let expected_paths: BTreeMap<String, String> = crate::skills::BUNDLED_SKILL_PATHS
        .iter()
        .map(|rel| {
            let bytes = std::fs::read(dir.join(rel)).unwrap();
            ((*rel).to_owned(), sha256_hex(&bytes))
        })
        .collect();

    assert_eq!(manifest_map, expected_paths);
}

#[test]
fn retired_skills_are_cleaned_during_offline_maintenance() {
    let home = tempfile::tempdir().unwrap();
    let skills_dir = home.path().join("skills");
    std::fs::create_dir_all(&skills_dir).unwrap();
    let retired = skills_dir.join("plan-orchestration/SKILL.md");
    let retired_content = "old managed Plan skill";
    std::fs::create_dir_all(retired.parent().unwrap()).unwrap();
    std::fs::write(&retired, retired_content).unwrap();
    let mut manifest = BundledManifest {
        version: "old".to_owned(),
        ..Default::default()
    };
    manifest.files.insert(
        "plan-orchestration/SKILL.md".to_owned(),
        sha256_hex(retired_content.as_bytes()),
    );
    for path in RETIRED_SKILL_PATHS
        .iter()
        .filter(|p| p.starts_with("avatar/"))
    {
        let file = skills_dir.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, retired_content).unwrap();
        manifest
            .files
            .insert((*path).to_owned(), sha256_hex(retired_content.as_bytes()));
    }
    let custom_avatar = skills_dir.join("avatar/references/motion.md");
    std::fs::write(&custom_avatar, "custom animation guidance").unwrap();
    let untracked_avatar = skills_dir.join("avatar/custom.json");
    std::fs::write(&untracked_avatar, "{}").unwrap();
    manifest.save(&skills_dir).unwrap();

    ensure_bundled_core_skills(home.path()).unwrap();
    assert!(!retired.exists(), "the previous managed skill is retired");
    assert!(!skills_dir.join("avatar/SKILL.md").exists());
    assert!(!skills_dir.join("avatar/scripts/anatomy_check.mjs").exists());
    assert_eq!(
        std::fs::read_to_string(custom_avatar).unwrap(),
        "custom animation guidance"
    );
    assert!(untracked_avatar.exists());
}

#[tokio::test]
async fn online_sync_installs_verifies_checksum_and_preserves_user_edits() {
    let source = catalog_skills_dir();
    let app = Router::new().route(
        "/*path",
        get({
            let source = source.clone();
            move |AxumPath(rel): AxumPath<String>| {
                let source = source.clone();
                async move {
                    if !is_safe_relative_path(&rel) && rel != "manifest.json" {
                        return (StatusCode::BAD_REQUEST, Vec::new());
                    }
                    match std::fs::read(source.join(&rel)) {
                        Ok(bytes) => (StatusCode::OK, bytes),
                        Err(_) => (StatusCode::NOT_FOUND, Vec::new()),
                    }
                }
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let home = tempfile::tempdir().unwrap();
    let base_url = format!("http://{addr}");
    let first = sync_skills_from(home.path(), &base_url).await.unwrap();
    assert_eq!(first.installed, crate::skills::BUNDLED_SKILL_PATHS.len());
    assert_eq!(first.updated, 0);

    let skill_path = home.path().join("skills/cli-delegation/SKILL.md");
    assert_eq!(
        std::fs::read_to_string(&skill_path).unwrap(),
        std::fs::read_to_string(source.join("cli-delegation/SKILL.md")).unwrap()
    );

    let visual_path = home.path().join("skills/visual-design/SKILL.md");
    let visual = std::fs::read_to_string(&visual_path).unwrap();
    let document = crate::skill_format::parse_installed("visual-design", &visual).unwrap();
    assert!(document.frontmatter.description.contains("review"));
    assert!(crate::skills::is_bundled("visual-design"));

    // Modify one skill locally; subsequent sync must preserve the user edit.
    let customized = "---\nname: cli-delegation\ndescription: local\n---\ncustom";
    std::fs::write(&skill_path, customized).unwrap();
    let second = sync_skills_from(home.path(), &base_url).await.unwrap();
    assert_eq!(second.installed, 0);
    assert_eq!(second.skipped_modified, 1);
    assert_eq!(
        second.up_to_date,
        crate::skills::BUNDLED_SKILL_PATHS.len() - 1
    );
    assert_eq!(std::fs::read_to_string(&skill_path).unwrap(), customized);

    server.abort();
}

#[tokio::test]
async fn online_sync_rejects_checksum_mismatch() {
    let app = Router::new()
        .route(
            "/manifest.json",
            get(|| async {
                r#"{"version":1,"files":[{"path":"demo/SKILL.md","sha256":"0000000000000000000000000000000000000000000000000000000000000000"}]}"#
            }),
        )
        .route("/demo/SKILL.md", get(|| async { "tampered" }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let home = tempfile::tempdir().unwrap();
    let err = sync_skills_from(home.path(), &format!("http://{addr}"))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("checksum mismatch"));
    assert!(!home.path().join("skills/demo/SKILL.md").exists());

    server.abort();
}

#[tokio::test]
async fn online_sync_falls_back_when_primary_manifest_returns_404() {
    let source = catalog_skills_dir();
    let primary_app = Router::new().route(
        "/*path",
        get(|| async { (StatusCode::NOT_FOUND, Vec::<u8>::new()) }),
    );
    let fallback_app = Router::new().route(
        "/*path",
        get({
            let source = source.clone();
            move |AxumPath(rel): AxumPath<String>| {
                let source = source.clone();
                async move {
                    if !is_safe_relative_path(&rel) && rel != "manifest.json" {
                        return (StatusCode::BAD_REQUEST, Vec::new());
                    }
                    match std::fs::read(source.join(&rel)) {
                        Ok(bytes) => (StatusCode::OK, bytes),
                        Err(_) => (StatusCode::NOT_FOUND, Vec::new()),
                    }
                }
            }
        }),
    );

    let primary_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let primary_addr = primary_listener.local_addr().unwrap();
    let primary_server = tokio::spawn(async move {
        let _ = axum::serve(primary_listener, primary_app).await;
    });

    let fallback_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let fallback_addr = fallback_listener.local_addr().unwrap();
    let fallback_server = tokio::spawn(async move {
        let _ = axum::serve(fallback_listener, fallback_app).await;
    });

    let home = tempfile::tempdir().unwrap();
    let report = sync_skills_with_fallback(
        home.path(),
        &format!("http://{primary_addr}"),
        &format!("http://{fallback_addr}"),
    )
    .await
    .unwrap();
    assert_eq!(report.installed, crate::skills::BUNDLED_SKILL_PATHS.len());
    assert!(home.path().join("skills/cli-delegation/SKILL.md").exists());

    primary_server.abort();
    fallback_server.abort();
}

#[tokio::test]
async fn online_sync_does_not_fall_back_on_non_404_manifest_error() {
    let source = catalog_skills_dir();
    let primary_app = Router::new().route(
        "/manifest.json",
        get(|| async { (StatusCode::INTERNAL_SERVER_ERROR, Vec::<u8>::new()) }),
    );
    let fallback_app = Router::new().route(
        "/*path",
        get({
            let source = source.clone();
            move |AxumPath(rel): AxumPath<String>| {
                let source = source.clone();
                async move {
                    match std::fs::read(source.join(&rel)) {
                        Ok(bytes) => (StatusCode::OK, bytes),
                        Err(_) => (StatusCode::NOT_FOUND, Vec::new()),
                    }
                }
            }
        }),
    );

    let primary_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let primary_addr = primary_listener.local_addr().unwrap();
    let primary_server = tokio::spawn(async move {
        let _ = axum::serve(primary_listener, primary_app).await;
    });

    let fallback_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let fallback_addr = fallback_listener.local_addr().unwrap();
    let fallback_server = tokio::spawn(async move {
        let _ = axum::serve(fallback_listener, fallback_app).await;
    });

    let home = tempfile::tempdir().unwrap();
    let primary_url = format!("http://{primary_addr}");
    let err = sync_skills_with_fallback(
        home.path(),
        &primary_url,
        &format!("http://{fallback_addr}"),
    )
    .await
    .unwrap_err();
    let message = err.to_string();
    assert!(message.contains("500"), "unexpected error: {message}");
    assert!(
        message.contains(&format!("{primary_url}/manifest.json")),
        "expected manifest URL in error: {message}"
    );
    assert!(!home.path().join("skills/cli-delegation/SKILL.md").exists());

    primary_server.abort();
    fallback_server.abort();
}
