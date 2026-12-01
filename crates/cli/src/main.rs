mod api_client;
mod commands;
mod journal;
mod service;
mod tailscale;
mod updater;

use clap::{Parser, Subcommand};

use rushdino_common::config::API_SECRET_ENV;
use rushdino_common::Result;

#[derive(Parser, Debug)]
#[command(name = "rushdino", about = "RushDino local AI agent platform")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Set up ~/.rushdino: directories, bundled skills and config
    Init(commands::init::InitArgs),
    /// Start the server as a background service
    Start {
        /// Run in this terminal instead of as a service
        #[arg(short, long)]
        foreground: bool,
        /// Supervise the backend and installed-release updates
        #[arg(long, hide = true, conflicts_with = "foreground")]
        managed: bool,
    },
    /// Stop the server
    Stop,
    /// Stop and start the server
    Restart,
    /// Show whether the server is running and healthy
    Status,
    /// Open the web workspace with a one-time launch link
    Open(commands::open::OpenArgs),
    /// Approve or manage RushDino Desktop pairing requests
    Pair(commands::pair::PairArgs),
    /// Install a newer release
    Upgrade {
        /// Take the newest beta release
        #[arg(long, conflicts_with = "version")]
        beta: bool,
        /// Install this release version
        #[arg(long)]
        version: Option<String>,
    },
    /// Manage automatic release updates
    Updates(commands::updates::UpdatesArgs),
    /// Install an older release
    Downgrade {
        /// Release version to install
        #[arg(long)]
        version: String,
    },
    /// Set API keys and provider profiles
    ///
    /// With no arguments on a terminal it asks for a provider profile. Secrets go to
    /// `credentials.toml`; profiles go to `config.toml`.
    Configure(commands::configure::ConfigureArgs),
    /// Show the running server's health
    Health,
    /// Show configured LLM provider connections and installed local CLI capabilities
    Capabilities(commands::capabilities::CapabilitiesArgs),
    /// Diagnose the running system
    Doctor(commands::doctor::DoctorArgs),
    /// Delete ~/.rushdino and start fresh
    Reset,
    /// Stop the service and delete ~/.rushdino
    Uninstall,
    /// Chat sessions: list, get, history and search past conversations
    #[command(alias = "sessions")]
    Session(commands::sessions::SessionsArgs),
    /// Teammates: list, create and assign work
    #[command(alias = "agents")]
    Agent(commands::agents::AgentsArgs),
    /// Board tasks: list, create, update, dispatch and delete Kanban cards
    #[command(alias = "tasks")]
    Task(commands::tasks::TaskArgs),
    /// Generate images
    #[command(alias = "images")]
    Image(commands::images::ImageArgs),
    /// Search memory files and Observations
    Memory(commands::search::MemoryArgs),
    /// Skills: list, install and remove
    #[command(alias = "skills")]
    Skill(commands::skills::SkillsArgs),
    /// Spaces: list, enable, disable and uninstall modules
    #[command(alias = "spaces")]
    Space(commands::spaces::SpaceArgs),
    /// Space Build: list, inspect and update Build Sessions and repositories
    Build(commands::build::BuildArgs),
    /// Space Research: list and update experiments, record runs and papers
    Research(commands::research::ResearchArgs),
    /// Space Office: list, read, create and rewrite Office pages
    Office(commands::office::OfficeArgs),
    /// Runs: list, start, wait for and abort
    #[command(alias = "runs")]
    Run(commands::runs::RunsArgs),
    /// Background processes: start, list, status, logs, wait for output and stop
    #[command(alias = "processes")]
    Process(commands::process::ProcessArgs),
    /// Read or change one config.toml value on the running server
    Config(commands::config::ConfigArgs),
    /// Read-only inspection of RushDino system state, metrics, traces, logs and endpoints
    Inspect(commands::inspect::InspectArgs),
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    // The server's durable shells re-run this executable as their worker.
    let worker = args.len() == 4 && args[1] == "--durable-shell-worker";
    // A foreground server takes the operator secret the macOS app hands it out of the
    // environment before any thread starts, so no child (an agent's shell above all) inherits it.
    // Client commands keep it: they read it to sign their requests.
    let api_secret = if is_foreground_start(&args) {
        let secret = std::env::var(API_SECRET_ENV)
            .ok()
            .filter(|secret| !secret.trim().is_empty());
        std::env::remove_var(API_SECRET_ENV);
        secret
    } else {
        None
    };
    // The desktop app hands its server a lifeline on stdin; only that server watches it,
    // and its own children never inherit the opt-in.
    let parent_lifeline = is_foreground_start(&args)
        && std::env::var_os(rushdino_server::parent_lifeline::PARENT_LIFELINE_ENV).is_some();
    std::env::remove_var(rushdino_server::parent_lifeline::PARENT_LIFELINE_ENV);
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
    if worker {
        if let Err(err) = runtime.block_on(rushdino_agent::durable_shell::run_worker(
            &args[2],
            args[3].clone().into(),
        )) {
            eprintln!("rushdino error: {err}");
            std::process::exit(1);
        }
        return;
    }
    if commands::scoped::handles(&args) {
        std::process::exit(runtime.block_on(commands::scoped::run(args)));
    }
    if let Err(err) = runtime.block_on(run(api_secret, parent_lifeline)) {
        eprintln!("rushdino error: {err}");
        std::process::exit(1);
    }
}

/// `rushdino start --foreground` (or `-f`): the invocation that runs the server in this process.
fn is_foreground_start(args: &[String]) -> bool {
    args.get(1).is_some_and(|arg| arg == "start")
        && args[2..]
            .iter()
            .any(|arg| arg == "--foreground" || arg == "-f")
}

async fn run(api_secret: Option<String>, parent_lifeline: bool) -> Result<()> {
    let cli = Cli::parse();

    match cli.command {
        Command::Init(args) => commands::init::run(args).await,
        Command::Start {
            foreground,
            managed,
        } => {
            if managed {
                updater::run_managed().await
            } else {
                commands::start::run(foreground, api_secret, parent_lifeline).await
            }
        }
        Command::Stop => commands::stop::run().await,
        Command::Restart => {
            commands::stop::run().await?;
            commands::start::run(false, None, false).await
        }
        Command::Status => commands::status::run().await,
        Command::Open(args) => commands::open::run(args).await,
        Command::Pair(args) => commands::pair::run(args).await,
        Command::Updates(args) => commands::updates::run(args).await,
        Command::Upgrade { beta, version } => commands::upgrade::run(beta, version).await,
        Command::Downgrade { version } => commands::downgrade::run(version).await,
        Command::Configure(args) => commands::configure::run(args).await,
        Command::Health => commands::health::run().await,
        Command::Capabilities(args) => commands::capabilities::run(args).await,
        Command::Doctor(args) => commands::doctor::run(args).await,
        Command::Reset => commands::reset::run().await,
        Command::Uninstall => commands::uninstall::run().await,
        Command::Session(args) => commands::sessions::run(args).await,
        Command::Agent(args) => commands::agents::run(args).await,
        Command::Task(args) => commands::tasks::run(args).await,
        Command::Image(args) => commands::images::run(args).await,
        Command::Memory(args) => commands::search::memory(args).await,
        Command::Skill(args) => commands::skills::run(args).await,
        Command::Space(args) => commands::spaces::run(args).await,
        Command::Build(args) => commands::build::run(args).await,
        Command::Research(args) => commands::research::run(args).await,
        Command::Office(args) => commands::office::run(args).await,
        Command::Run(args) => commands::runs::run(args).await,
        Command::Process(args) => commands::process::run(args).await,
        Command::Config(args) => commands::config::run(args).await,
        Command::Inspect(args) => commands::inspect::run(args).await,
    }
}
