//! Test-only child server. Production `main` never calls the relaxed state builder.
use rushdino_common::config::API_SECRET_ENV;

mod dream_control;

fn main() {
    // Match production's secret handoff before any worker thread can inherit it.
    let api_secret = std::env::var(API_SECRET_ENV)
        .ok()
        .filter(|secret| !secret.trim().is_empty());
    std::env::remove_var(API_SECRET_ENV);
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("test runtime");
    let result = runtime.block_on(rushdino_server::run_server_for_tests(
        api_secret,
        dream_control::mount,
    ));
    if let Err(error) = result {
        eprintln!("test server error: {error}");
        std::process::exit(1);
    }
}
