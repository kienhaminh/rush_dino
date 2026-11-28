use std::sync::Arc;

use rushdino_agent::tool_registry::Tool;
use serde_json::{json, Value};

use super::ListSpacesTool;
use crate::spaces::SpaceHost;

#[tokio::test]
async fn list_spaces_returns_empty_without_host_and_lists_status_with_host() {
    let without_host = ListSpacesTool::new(None);
    assert_eq!(without_host.name(), "list_spaces");
    assert!(without_host.concurrency_safe());
    assert_eq!(without_host.parameters()["additionalProperties"], false);
    let empty: Value = serde_json::from_str(&without_host.execute(json!({})).await.unwrap()).unwrap();
    assert_eq!(empty, json!({ "items": [] }));

    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("data.db");
    let pool = rushdino_common::test_db::file_pool(&db_path).await.unwrap();
    let spaces_dir = dir.path().join("spaces");
    let (office_pkg, _) = rushdino_space::install_package_from_source("builtin:office", &spaces_dir)
        .await
        .unwrap();
    let (build_pkg, _) = rushdino_space::install_package_from_source("builtin:build", &spaces_dir)
        .await
        .unwrap();
    let host = Arc::new(
        SpaceHost::new_with_packages_dir(
            pool,
            &db_path,
            vec![Arc::new(office_pkg), Arc::new(build_pkg)],
            Some(spaces_dir),
        )
        .await
        .unwrap(),
    );
    host.switch(&["office".to_owned()], None).await;

    let with_host = ListSpacesTool::new(Some(host));
    let listed: Value = serde_json::from_str(&with_host.execute(json!({})).await.unwrap()).unwrap();
    let items = listed["items"].as_array().unwrap();
    let office = items.iter().find(|entry| entry["id"] == "office").unwrap();
    assert_eq!(office["enabled"], true);
    let build = items.iter().find(|entry| entry["id"] == "build").unwrap();
    assert_eq!(build["enabled"], false);
}
