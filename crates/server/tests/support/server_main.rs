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
        |app, state, addr| {
            // Install the mock before starting any poller, including on restart.
            if let Some(port) = std::env::var_os("RUSHDINO_TEST_TELEGRAM_PORT") {
                let port: u16 = port.to_str().unwrap().parse().expect("loopback test port");
                futures::executor::block_on(
                    state.set_telegram_api_base_for_tests(&format!("http://127.0.0.1:{port}")),
                );
            }
            if let Some(path) = std::env::var_os("RUSHDINO_TEST_ENDPOINT_FILE") {
                let path = std::path::PathBuf::from(path);
                let pending = path.with_extension("tmp");
                std::fs::write(&pending, addr.to_string()).expect("write bound test address");
                std::fs::rename(pending, path).expect("publish bound test address");
            }
            dream_control::mount(app, state)
        },
    ));
    if let Err(error) = result {
        eprintln!("test server error: {error}");
        std::process::exit(1);
    }
}
