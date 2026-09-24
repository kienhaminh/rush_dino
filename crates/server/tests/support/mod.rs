//! Temp-home fixtures using production composition and real SQLx migrations.
use rushdino_common::{config::ProviderProfile, db, init, AppConfig, CredentialsConfig};
use rushdino_server::build_app;
use std::{path::Path, sync::Arc};

// Each integration test is a separate crate; some use only build_test_app.
#[allow(dead_code)]
pub async fn create_test_app(home: &Path, profiles: Vec<ProviderProfile>) -> axum::Router {
    init::ensure_rushdino_dir_at(home).expect("create rushdino home");
    let mut config =
        AppConfig::load_from_path(&home.join("config.toml")).expect("load default config");
    config.default_profile_id = profiles.first().map(|profile| profile.id.clone());
    config.profiles = profiles;
    build_test_app(home, config, CredentialsConfig::default()).await
}

/// Caller supplies only fixture credentials. This helper never loads user auth.
/// Startup itself does not perform inference; tests choose offline providers.
pub async fn build_test_app(
    home: &Path,
    mut config: AppConfig,
    credentials: CredentialsConfig,
) -> axum::Router {
    init::ensure_rushdino_dir_at(home).expect("create rushdino home");
    config.data_dir = home.to_path_buf();
    std::fs::write(
        home.join("agents").join("software-engineer.md"),
        "---\nname: software-engineer\ndescription: Offline smoke agent\n---\n\nYou are the offline smoke-test agent.\n",
    ).expect("seed default workflow agent");
    let config_path = home.join("config.toml");
    let credentials_path = home.join("credentials.toml");
    config.save_to_path(&config_path).expect("save config");
    credentials
        .save_to_path(&credentials_path)
        .expect("save fixture credentials");
    let pool = Arc::new(
        db::init_pool(&home.join("data.db"))
            .await
            .expect("init pool"),
    );
    db::run_migrations(pool.as_ref())
        .await
        .expect("run migrations");
    build_app(
        Arc::new(config),
        Arc::new(credentials),
        config_path,
        credentials_path,
        pool,
    )
    .await
    .expect("build app")
}
