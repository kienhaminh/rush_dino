/// The macOS app hands its per-launch operator secret over in this variable.
const API_SECRET_ENV: &str = "RUSH_DINO_API_SECRET";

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

    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(err) => {
            eprintln!("rushdino error: cannot start the async runtime: {err}");
            std::process::exit(1);
        }
    };
    if let Err(err) = runtime.block_on(rushdino_server::run_server(api_secret)) {
        eprintln!("rushdino error: {err}");
        std::process::exit(1);
    }
}
