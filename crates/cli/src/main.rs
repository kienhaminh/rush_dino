//! `rushdino` binary entry point.
use clap::Parser;
use rushdino_cli::{
    cli::{Cli, Command},
    commands,
};
use rushdino_common::{Result, config::API_SECRET_ENV};

fn main() {
    let cli = Cli::parse();

    // Strip the operator API secret from process env before starting Tokio threads
    // so spawned bot shell processes never inherit it (ADR 0061).
    let api_secret = if matches!(
        cli.command,
        Command::Start { foreground: true } | Command::Dev { .. }
    ) {
        let secret = std::env::var(API_SECRET_ENV)
            .ok()
            .filter(|s| !s.trim().is_empty());
        // SAFETY: Called on the main thread before Tokio spawns any worker threads.
        unsafe {
            std::env::remove_var(API_SECRET_ENV);
        }
        secret
    } else {
        None
    };

    let runtime = match tokio::runtime::Runtime::new() {
        Ok(rt) => rt,
        Err(err) => {
            eprintln!("error: failed to start async runtime: {err}");
            std::process::exit(1);
        }
    };

    if let Err(err) = runtime.block_on(dispatch(cli, api_secret)) {
        eprintln!("error: {err}");
        std::process::exit(1);
    }
}

async fn dispatch(cli: Cli, api_secret: Option<String>) -> Result<()> {
    match cli.command {
        Command::Init => commands::init::run(),
        Command::Start { foreground } => commands::server::start(foreground, api_secret).await,
        Command::Dev { fresh } => commands::server::dev(fresh, api_secret).await,
        Command::Stop => commands::server::stop(),
        Command::Restart => commands::server::restart().await,
        Command::Status { json } => commands::server::status(cli.url.as_deref(), json).await,
        Command::Chat {
            message,
            conversation,
        } => commands::chat::run(cli.url.as_deref(), message, conversation).await,
    }
}
