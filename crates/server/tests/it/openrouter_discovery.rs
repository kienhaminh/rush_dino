use std::{
    path::Path,
    sync::{Arc, Mutex},
};

use axum::{extract::State, http::StatusCode, routing::get, Json, Router};
use rushdino_common::{AppConfig, CredentialsConfig};
use serde_json::{json, Value};

use crate::support::{self, signed::serve};

type Catalog = Arc<Mutex<(StatusCode, Value)>>;

async fn models(State(catalog): State<Catalog>) -> (StatusCode, Json<Value>) {
    let catalog = catalog.lock().unwrap();
    (catalog.0, Json(catalog.1.clone()))
}

fn model(id: &str, pricing: Value) -> Value {
    json!({"id":id,"name":id,"pricing":pricing,"architecture":{"output_modalities":["text"]}})
}

fn metadata<'a>(catalog: &'a Value, id: &str) -> &'a Value {
    &catalog
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == id)
        .unwrap()["openrouter"]
}

async fn list(client: &reqwest::Client, base: &str, id: &str) -> Value {
    client
        .get(format!("{base}/api/providers/{id}/models"))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap()
}

async fn sync(client: &reqwest::Client, base: &str, id: &str) -> Value {
    client
        .get(format!("{base}/api/providers/{id}/verify"))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    list(client, base, id).await
}

#[tokio::test]
async fn model_list_hides_old_gpt_versions_from_gateway_catalogs() {
    let home = tempfile::tempdir().unwrap();
    let ids = [
        "openai/gpt-4o",
        "openai/gpt-5",
        "openai/gpt-5-mini",
        "openai/gpt-5.5-pro",
        "openai/GPT-5.4",
        "openai/gpt-5.6",
        "openai/gpt-5.10",
        "openai/gpt-6",
        "vendor/gpt-oss-20b",
        "vendor/claude-4",
        "vendor/my-gpt-4",
        "openai/o3",
    ];
    let remote: Catalog = Arc::new(Mutex::new((
        StatusCode::OK,
        json!({"data": ids.iter().map(|id| model(id, Value::Null)).collect::<Vec<_>>()}),
    )));
    let upstream = serve(
        Router::new()
            .route("/api/v1/models", get(models))
            .with_state(remote),
    )
    .await;
    let base = serve(
        support::build_test_app(
            home.path(),
            AppConfig::default(),
            CredentialsConfig::default(),
        )
        .await,
    )
    .await;
    let client = reqwest::Client::new();
    let profile: Value = client.post(format!("{base}/api/profiles")).json(&json!({"name":"Gateway","provider_kind":"openrouter","auth_method":"apikey","base_url":format!("{upstream}/api/v1"),"api_key":"fixture-key"})).send().await.unwrap().error_for_status().unwrap().json().await.unwrap();
    let id = profile["id"].as_str().unwrap();
    let verification: Value = client
        .get(format!("{base}/api/providers/{id}/verify"))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let listed = list(&client, &base, id).await;
    let actual: Vec<_> = listed
        .as_array()
        .unwrap()
        .iter()
        .map(|model| model["id"].as_str().unwrap())
        .collect();
    let mut expected = ids[5..].to_vec();
    expected.sort_unstable();
    assert_eq!(actual, expected);
    assert_eq!(verification["modelCount"], actual.len());
    let cache = std::fs::read_dir(home.path().join("model-catalogs"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let cached: Value = serde_json::from_slice(&std::fs::read(cache).unwrap()).unwrap();
    assert!(cached["models"]
        .as_array()
        .unwrap()
        .iter()
        .any(|model| model["id"] == "openai/gpt-5.5-pro"));
}

// Failure cases: paid/unknown prices labelled free, alpha mistaken for stealth,
// baseline noise, duplicate discoveries, legacy cache, restart and failed sync.
#[tokio::test]
async fn discovers_new_free_and_stealth_models_across_sync_and_restart() {
    let home = tempfile::tempdir().unwrap();
    let now = chrono::Utc::now().timestamp();
    let free = json!({"prompt":"0","completion":"0.0","request":"0"});
    let mut recent = model("vendor/recent:free", free.clone());
    recent["created"] = json!(now - 60);
    let baseline = vec![
        model("vendor/old:free", free.clone()),
        recent,
        model(
            "vendor/paid",
            json!({"prompt":"0.0001","completion":"0.0002"}),
        ),
        model("vendor/unknown:free", Value::Null),
        model("vendor/alpha", free.clone()),
    ];
    let remote: Catalog = Arc::new(Mutex::new((StatusCode::OK, json!({"data":baseline}))));
    let upstream = serve(
        Router::new()
            .route("/api/v1/models", get(models))
            .with_state(remote.clone()),
    )
    .await;
    let base = serve(
        support::build_test_app(
            home.path(),
            AppConfig::default(),
            CredentialsConfig::default(),
        )
        .await,
    )
    .await;
    let client = reqwest::Client::new();
    let profile: Value = client.post(format!("{base}/api/profiles")).json(&json!({"name":"Discovery","provider_kind":"openrouter","auth_method":"apikey","base_url":format!("{upstream}/api/v1"),"api_key":"sk-or-v1-discovery-fixture"})).send().await.unwrap().error_for_status().unwrap().json().await.unwrap();
    let id = profile["id"].as_str().unwrap();
    let first = list(&client, &base, id).await;
    assert_eq!(metadata(&first, "vendor/old:free")["is_free"], true);
    assert!(metadata(&first, "vendor/old:free")["free_detected_at"].is_null());
    assert_eq!(
        metadata(&first, "vendor/recent:free")["free_detected_at"],
        now - 60
    );
    assert_eq!(metadata(&first, "vendor/alpha")["is_stealth"], false);
    assert_eq!(metadata(&first, "vendor/unknown:free")["is_free"], false);
    assert_eq!(metadata(&first, "vendor/paid")["is_free"], false);

    let mut described = model("vendor/mystery", free.clone());
    described["description"] = json!("This is a stealth model from an anonymous provider.");
    let mut former = model("vendor/revealed", free.clone());
    former["description"] = json!("This was a stealth model, now revealed.");
    let mut added = baseline.clone();
    added.extend([
        model("stealth/hidden", free.clone()),
        described,
        former,
        model("vendor/paid:free", json!({"prompt":"0.1","completion":"0"})),
        model(
            "vendor/request-fee",
            json!({"prompt":"0","completion":"0","request":"0.01"}),
        ),
        model(
            "vendor/malformed",
            json!({"prompt":"unknown","completion":"0"}),
        ),
        model(
            "vendor/underflow",
            json!({"prompt":"1e-9999","completion":"0"}),
        ),
        model("vendor/negative", json!({"prompt":"-1","completion":"0"})),
    ]);
    added.iter_mut().find(|m| m["id"] == "vendor/paid").unwrap()["pricing"] = free.clone();
    remote.lock().unwrap().1 = json!({"data":added});
    let discovered = sync(&client, &base, id).await;
    assert_eq!(metadata(&discovered, "stealth/hidden")["is_free"], true);
    assert_eq!(metadata(&discovered, "stealth/hidden")["is_stealth"], true);
    let detected = metadata(&discovered, "stealth/hidden")["free_detected_at"]
        .as_i64()
        .unwrap();
    assert!(detected >= now && detected <= chrono::Utc::now().timestamp());
    assert_eq!(metadata(&discovered, "vendor/mystery")["is_stealth"], true);
    assert_eq!(
        metadata(&discovered, "vendor/revealed")["is_stealth"],
        false
    );
    assert!(metadata(&discovered, "vendor/paid")["free_detected_at"]
        .as_i64()
        .is_some());
    for id in [
        "vendor/paid:free",
        "vendor/request-fee",
        "vendor/malformed",
        "vendor/underflow",
        "vendor/negative",
    ] {
        assert_eq!(metadata(&discovered, id)["is_free"], false, "{id}");
    }
    assert_eq!(sync(&client, &base, id).await, discovered);
    remote.lock().unwrap().1 = json!({"data":baseline});
    sync(&client, &base, id).await;
    remote.lock().unwrap().1 = json!({"data":added});
    assert_eq!(sync(&client, &base, id).await, discovered);
    remote.lock().unwrap().0 = StatusCode::SERVICE_UNAVAILABLE;
    assert_eq!(sync(&client, &base, id).await, discovered);

    let config = AppConfig::load_from_path(&home.path().join("config.toml")).unwrap();
    let credentials =
        CredentialsConfig::load_from_path(&home.path().join("credentials.toml")).unwrap();
    let restarted = serve(support::build_test_app(home.path(), config, credentials).await).await;
    assert_eq!(list(&client, &restarted, id).await, discovered);
    remote.lock().unwrap().0 = StatusCode::OK;
    assert_eq!(sync(&client, &restarted, id).await, discovered);

    let cache = std::fs::read_dir(home.path().join("model-catalogs"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let mut legacy: Value = serde_json::from_slice(&std::fs::read(&cache).unwrap()).unwrap();
    legacy
        .as_object_mut()
        .unwrap()
        .remove("discovery_initialized");
    legacy.as_object_mut().unwrap().remove("free_history");
    for m in legacy["models"].as_array_mut().unwrap() {
        m.as_object_mut().unwrap().remove("openrouter");
    }
    std::fs::write(&cache, serde_json::to_vec(&legacy).unwrap()).unwrap();
    let config = AppConfig::load_from_path(&home.path().join("config.toml")).unwrap();
    let credentials =
        CredentialsConfig::load_from_path(&home.path().join("credentials.toml")).unwrap();
    let upgraded = serve(support::build_test_app(home.path(), config, credentials).await).await;
    let migrated = list(&client, &upgraded, id).await;
    assert!(metadata(&migrated, "stealth/hidden")["free_detected_at"].is_null());
    assert_eq!(metadata(&migrated, "stealth/hidden")["is_stealth"], true);

    let artifact = Path::new(env!("CARGO_TARGET_TMPDIR")).join("openrouter-discovery.json");
    std::fs::create_dir_all(artifact.parent().unwrap()).unwrap();
    std::fs::write(
        artifact,
        serde_json::to_vec_pretty(
            &json!({"baseline":first,"discovered":discovered,"migrated":migrated}),
        )
        .unwrap(),
    )
    .unwrap();
}
