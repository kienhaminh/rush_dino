//! Operator review across interrupted promotion publication and undo.
use crate::support::{self, server::open_db};
use reqwest::{Method, StatusCode};
use rushdino_common::{AppConfig, CredentialsConfig};
use serde_json::json;

#[tokio::test]
async fn staged_promotions_recover_and_keep_scope_and_rejection() {
    let home = tempfile::tempdir().unwrap();
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).unwrap();
    let folders = tempfile::tempdir().unwrap();
    let space = folders.path().join("space");
    let other = folders.path().join("other");
    std::fs::create_dir_all(&space).unwrap();
    std::fs::create_dir_all(&other).unwrap();
    let port = support::free_port();
    let mut config = AppConfig::load_from_path(&home.path().join("config.toml")).unwrap();
    config.port = port;
    config.data_dir = home.path().into();
    config.db_path = home.path().join("data.db");
    config
        .save_to_path(&home.path().join("config.toml"))
        .unwrap();
    let secret = "promotion-test-secret";
    CredentialsConfig {
        api_secret: Some(secret.into()),
        ..Default::default()
    }
    .save_to_path(&home.path().join("credentials.toml"))
    .unwrap();
    let mut server = support::server::start_server(home.path(), port, secret).await;
    let pool = open_db(home.path()).await;
    let space = space.canonicalize().unwrap();
    let other = other.canonicalize().unwrap();
    for (id, path) in [("space", &space), ("other", &other)] {
        sqlx::query("INSERT INTO spaces(id,name,path) VALUES(?1,?1,?2)")
            .bind(id)
            .bind(path.to_str().unwrap())
            .execute(&pool)
            .await
            .unwrap();
    }
    sqlx::query("INSERT INTO dream_runs(id,trigger,status,started_at) VALUES('dream','manual','completed','now')").execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO observations(id,source_id,provenance,kind,content,created_at) VALUES('obs','source','user','feedback','Always cite the source','now')").execute(&pool).await.unwrap();
    for (id, record) in [("proposal", "memory"), ("reject", "memory2")] {
        sqlx::query("INSERT INTO derived_records(id,kind,subject,attribute,claim_scope,memory_scope,polarity,text,evidence_json,status,version,created_at,updated_at) VALUES(?1,'memory','s',?1,'global','project:space','positive','Cite sources','[\"obs\"]','active',1,'now','now')").bind(record).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO context_promotions(id,dream_id,record_id,base_version,space_id,text,evidence_json,status,created_at,updated_at) VALUES(?1,'dream',?2,1,'space','Cite sources','[\"obs\"]','pending','now','now')").bind(id).bind(record).execute(&pool).await.unwrap();
    }
    let list = server.api.get("/api/knowledge/promotions").await;
    assert!(list["promotions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|p| p["evidence"][0]["content"] == "Always cite the source"));
    // A crash after the durable file write but before the database commit leaves this exact file.
    let path = "knowledge-promotion-proposal.md";
    let content = "---\ntype: note\ntitle: Promoted Memory\nstatus: active\n---\n\nCite sources\n\n<!-- Memory: memory; evidence: [\"obs\"] -->\n";
    std::fs::write(space.join(path), content).unwrap();
    server.crash().await;
    let server = support::server::start_server(home.path(), port, secret).await;
    let (status, _) = server
        .api
        .call(
            Method::GET,
            &format!("/api/spaces/space/knowledge/open?path={path}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(server.api.get("/api/spaces/space/knowledge").await["items"]
        .as_array()
        .unwrap()
        .is_empty());
    let (status, applied) = server
        .api
        .call(
            Method::POST,
            "/api/knowledge/promotions/proposal/apply",
            None,
        )
        .await;
    assert!(status.is_success(), "{status}: {applied}");
    let revision = applied["revisionId"].as_str().unwrap();
    let (status, replay) = server
        .api
        .call(
            Method::POST,
            "/api/knowledge/promotions/proposal/apply",
            None,
        )
        .await;
    assert!(status.is_success());
    assert_eq!(replay["revisionId"], revision);
    let (status, _) = server
        .api
        .call(
            Method::GET,
            &format!("/api/spaces/other/knowledge/open?path={path}&revision={revision}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, rejected) = server
        .api
        .call(
            Method::POST,
            "/api/knowledge/promotions/reject/reject",
            Some(json!({"reason":"not suitable"})),
        )
        .await;
    assert!(status.is_success(), "{status}: {rejected}");
    assert_eq!(rejected["status"], "rejected");
    assert_eq!(
        server
            .api
            .call(Method::POST, "/api/knowledge/promotions/reject/apply", None)
            .await
            .0,
        StatusCode::CONFLICT
    );
    let (status, undone) = server
        .api
        .call(
            Method::POST,
            "/api/knowledge/promotions/proposal/undo",
            Some(json!({"reason":"restore"})),
        )
        .await;
    assert!(status.is_success(), "{status}: {undone}");
    let states: Vec<(String, String)> =
        sqlx::query_as("SELECT id,status FROM derived_records ORDER BY id")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(
        states,
        vec![
            ("memory".into(), "active".into()),
            ("memory2".into(), "active".into())
        ]
    );
    assert_eq!(std::fs::read_to_string(space.join(path)).unwrap(), content);
    assert_eq!(
        server
            .api
            .call(
                Method::GET,
                &format!("/api/spaces/space/knowledge/open?path={path}"),
                None
            )
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert!(server
        .api
        .call(
            Method::GET,
            &format!("/api/spaces/space/knowledge/open?path={path}&revision={revision}"),
            None
        )
        .await
        .0
        .is_success());
    server.kill().await;
}
