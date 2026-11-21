// The macOS app hands its per-launch operator secret over in this variable.
use rushdino_common::config::API_SECRET_ENV;

fn main() {
    // Taken out before any thread starts, so no child (an agent's shell above all) inherits the
    // operator's secret (ADR 0063).
    let api_secret = std::env::var(API_SECRET_ENV)
        .ok()
        .filter(|secret| !secret.trim().is_empty());
    std::env::remove_var(API_SECRET_ENV);

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();

    let args: Vec<_> = std::env::args().collect();
    let worker = args
        .get(1)
        .is_some_and(|arg| arg == "--durable-shell-worker")
        && args.len() == 4;
    let mut builder = if worker {
        tokio::runtime::Builder::new_current_thread()
    } else {
        tokio::runtime::Builder::new_multi_thread()
    };
    let runtime = match builder.enable_all().build() {
        Ok(runtime) => runtime,
        Err(err) => {
            eprintln!("rushdino error: cannot start the async runtime: {err}");
            std::process::exit(1);
        }
    };
    let result = if worker {
        runtime.block_on(rushdino_agent::durable_shell::run_worker(
            &args[2],
            args[3].clone().into(),
        ))
    } else {
        runtime.block_on(rushdino_server::run_server(api_secret, Vec::new()))
    };
    if let Err(err) = result {
        eprintln!("rushdino error: {err}");
        std::process::exit(1);
    }
}
