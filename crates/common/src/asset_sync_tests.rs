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
        .chain(["verify-work/SKILL.md"].iter())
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
    assert!(!skills_dir.join("verify-work/SKILL.md").exists());
    assert!(!skills_dir.join("avatar/SKILL.md").exists());
    assert!(!skills_dir.join("avatar/scripts/anatomy_check.mjs").exists());
    assert_eq!(
        std::fs::read_to_string(custom_avatar).unwrap(),
        "custom animation guidance"
    );
    assert!(untracked_avatar.exists());
}

async fn serve(app: Router) -> (String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (format!("http://{addr}"), server)
}

fn catalog_app() -> Router {
    Router::new().route(
        "/*path",
        get(|AxumPath(rel): AxumPath<String>| async move {
            if rel != "manifest.json" && !is_safe_relative_path(&rel) {
                return Err(StatusCode::BAD_REQUEST);
            }
            std::fs::read(catalog_skills_dir().join(rel)).map_err(|_| StatusCode::NOT_FOUND)
        }),
    )
}

async fn failing_manifest(status: StatusCode) -> (String, tokio::task::JoinHandle<()>) {
    serve(Router::new().route("/manifest.json", get(move || async move { status }))).await
}

#[tokio::test]
async fn online_sync_installs_verifies_checksum_and_preserves_user_edits() {
    let (base_url, server) = serve(catalog_app()).await;
    let home = tempfile::tempdir().unwrap();
    let first = sync_skills_from(home.path(), &base_url).await.unwrap();
    assert_eq!(first.installed, crate::skills::BUNDLED_SKILL_PATHS.len());
    assert_eq!(first.updated, 0);

    let skill_path = home.path().join("skills/manage-bots/SKILL.md");
    assert_eq!(
        std::fs::read_to_string(&skill_path).unwrap(),
        std::fs::read_to_string(catalog_skills_dir().join("manage-bots/SKILL.md")).unwrap()
    );

    for name in ["video", "space-authoring"] {
        assert!(!home.path().join("skills").join(name).exists());
        assert!(!crate::skills::is_bundled(name));
    }

    // Modify one skill locally; subsequent sync must preserve the user edit.
    let customized = "---\nname: manage-bots\ndescription: local\n---\ncustom";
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
async fn stale_catalog_does_not_shadow_plugins_or_publish_incomplete_skills() {
    let home = tempfile::tempdir().unwrap();
    let entry = |path: &str| serde_json::json!({"path": path, "sha256": sha256_hex(b"body")});
    let manifest = serde_json::json!({"files": [
        entry("modern-web-guidance/SKILL.md"),
        entry("verify-work/SKILL.md"),
        entry("video/SKILL.md"),
        entry("video/references/editing.md"),
        entry("space-authoring/SKILL.md"),
        entry("z-sample/SKILL.md"),
        entry("z-sample/references/missing.md")
    ]});
    let app = Router::new()
        .route(
            "/manifest.json",
            get(move || async move { axum::Json(manifest) }),
        )
        .route("/modern-web-guidance/SKILL.md", get(|| async { "body" }))
        .route("/z-sample/SKILL.md", get(|| async { "body" }));
    let (url, server) = serve(app).await;
    let err = sync_skills_from(home.path(), &url).await.unwrap_err();
    assert!(err.to_string().contains("z-sample/references/missing.md"));
    assert!(!home
        .path()
        .join("skills/modern-web-guidance/SKILL.md")
        .exists());
    assert!(!home.path().join("skills/verify-work/SKILL.md").exists());
    assert!(!home.path().join("skills/z-sample/SKILL.md").exists());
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
    let (base_url, server) = serve(app).await;
    let home = tempfile::tempdir().unwrap();
    let err = sync_skills_from(home.path(), &base_url).await.unwrap_err();
    assert!(err.to_string().contains("checksum mismatch"));
    assert!(!home.path().join("skills/demo/SKILL.md").exists());

    server.abort();
}

#[tokio::test]
async fn online_sync_falls_back_when_primary_manifest_returns_404() {
    let (primary_url, primary_server) = failing_manifest(StatusCode::NOT_FOUND).await;
    let (fallback_url, fallback_server) = serve(catalog_app()).await;
    let home = tempfile::tempdir().unwrap();
    let report = sync_skills_with_fallback(home.path(), &primary_url, &fallback_url)
        .await
        .unwrap();
    assert_eq!(report.installed, crate::skills::BUNDLED_SKILL_PATHS.len());
    assert!(home.path().join("skills/manage-bots/SKILL.md").exists());

    primary_server.abort();
    fallback_server.abort();
}

#[tokio::test]
async fn online_sync_does_not_fall_back_on_non_404_manifest_error() {
    let (primary_url, primary_server) = failing_manifest(StatusCode::INTERNAL_SERVER_ERROR).await;
    let (fallback_url, fallback_server) = serve(catalog_app()).await;
    let home = tempfile::tempdir().unwrap();
    let err = sync_skills_with_fallback(home.path(), &primary_url, &fallback_url)
        .await
        .unwrap_err();
    let message = err.to_string();
    assert!(message.contains("500"), "unexpected error: {message}");
    assert!(
        message.contains(&format!("{primary_url}/manifest.json")),
        "expected manifest URL in error: {message}"
    );
    assert!(!home.path().join("skills/manage-bots/SKILL.md").exists());

    primary_server.abort();
    fallback_server.abort();
}

#[test]
fn plugin_migration_retires_pristine_skills_and_keeps_custom_video_references() {
    let paths = [
        "video/SKILL.md",
        "video/references/editing.md",
        "space-authoring/SKILL.md",
    ];
    for customized in [None, Some(paths[0]), Some(paths[1]), Some(paths[2])] {
        let home = tempfile::tempdir().unwrap();
        let skills = home.path().join("skills");
        let mut manifest = BundledManifest::default();
        for path in paths {
            let file = skills.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, "shipped").unwrap();
            manifest
                .files
                .insert(path.to_owned(), sha256_hex(b"shipped"));
        }
        if let Some(path) = customized {
            std::fs::write(skills.join(path), "custom").unwrap();
        }
        manifest.save(&skills).unwrap();
        for _ in 0..2 {
            ensure_bundled_core_skills(home.path()).unwrap();
            assert!(BundledManifest::load(&skills).files.is_empty());
            for path in paths {
                let keep =
                    customized.is_some_and(|p| p.split('/').next() == path.split('/').next());
                assert_eq!(skills.join(path).exists(), keep, "{customized:?}: {path}");
            }
            if let Some(path) = customized {
                assert_eq!(
                    std::fs::read_to_string(skills.join(path)).unwrap(),
                    "custom"
                );
            }
        }
    }
}

#[test]
fn every_catalog_plugin_skill_parses_with_its_declared_name() {
    for plugin in rushdino_catalog::plugins::PLUGINS {
        for name in plugin.skills {
            let path = format!("skills/{name}/SKILL.md");
            let file = plugin.files.iter().find(|file| file.path == path).unwrap();
            let raw = std::str::from_utf8(file.contents).unwrap();
            crate::skill_format::parse_installed(name, raw)
                .unwrap_or_else(|err| panic!("{}/{path}: {err}", plugin.id));
        }
    }
}
