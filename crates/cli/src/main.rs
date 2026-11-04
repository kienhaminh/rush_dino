mod api_client;
mod commands;
mod journal;
mod service;
mod tailscale;
mod updater;

use clap::{Parser, Subcommand};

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
    /// Diagnose the running system
    Doctor(commands::doctor::DoctorArgs),
    /// Delete ~/.rushdino and start fresh
    Reset,
    /// Stop the service and delete ~/.rushdino
    Uninstall,
    /// Chat sessions: list, get, history and search past conversations
    #[command(alias = "sessions")]
    Session(commands::sessions::SessionsArgs),
    /// Manage Projects, folders, Library documents, Workflows, conversations and Specs
    #[command(alias = "projects")]
    Project(commands::projects::ProjectsArgs),
    /// Manage Workflow definitions and inspect Workflow runs
    Workflow(commands::workflow::WorkflowArgs),
    /// Durable tasks: list, create and start, resume or cancel
    #[command(alias = "tasks")]
    Task(commands::tasks::TasksArgs),
    /// Teammates: list, create and assign work
    #[command(alias = "agents")]
    Agent(commands::agents::AgentsArgs),
    /// Generate images
    #[command(alias = "images")]
    Image(commands::images::ImageArgs),
    /// Repository context for any folder, without the server: map, symbol, status, diff
    Repo(commands::repo::RepoArgs),
    /// Search memory files and Observations
    Memory(commands::search::MemoryArgs),
    /// Search a project's library
    Knowledge(commands::search::KnowledgeArgs),
    /// Skills: list, install and remove
    #[command(alias = "skills")]
    Skill(commands::skills::SkillsArgs),
    /// Review Dreamer skill proposals; acknowledgement does not apply changes
    SkillProposal(commands::skill_proposals::SkillProposalArgs),
    /// Runs: list, start, wait for and abort
    #[command(alias = "runs")]
    Run(commands::runs::RunsArgs),
    /// Schedule recurring work
    Cron(commands::cron::CronArgs),
    /// Run a project branch in its own worktree and reach it at a *.localhost URL
    Env(commands::env::EnvArgs),
    /// List and remove retained delegation worktrees
    Worktree(commands::worktrees::WorktreeArgs),
    /// Background processes: start, list, status, logs, wait for output and stop
    #[command(alias = "processes")]
    Process(commands::process::ProcessArgs),
    /// Read or change one config.toml value on the running server
    Config(commands::config::ConfigArgs),
    /// Halt or resume all autonomous work; works while the server is down
    KillSwitch(commands::kill_switch::KillSwitchArgs),
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    if let Some(dir) = std::env::var_os(rushdino_agent::experiments::cli_fixtures::TRIAL_CLI_ENV) {
        std::process::exit(commands::trial_cli::run(
            std::path::Path::new(&dir),
            args.get(1..).unwrap_or_default(),
        ));
    }
    if commands::scoped::handles(&args) {
        std::process::exit(commands::scoped::run(args).await);
    }
    if let Err(err) = run().await {
        eprintln!("rushdino error: {err}");
        std::process::exit(1);
    }
}

async fn run() -> Result<()> {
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
                commands::start::run(foreground).await
            }
        }
        Command::Stop => commands::stop::run().await,
        Command::Restart => {
            commands::stop::run().await?;
            commands::start::run(false).await
        }
        Command::Status => commands::status::run().await,
        Command::Open(args) => commands::open::run(args).await,
        Command::Updates(args) => commands::updates::run(args).await,
        Command::Upgrade { beta, version } => commands::upgrade::run(beta, version).await,
        Command::Downgrade { version } => commands::downgrade::run(version).await,
        Command::Configure(args) => commands::configure::run(args).await,
        Command::Health => commands::health::run().await,
        Command::Doctor(args) => commands::doctor::run(args).await,
        Command::Reset => commands::reset::run().await,
        Command::Uninstall => commands::uninstall::run().await,
        Command::Session(args) => commands::sessions::run(args).await,
        Command::Project(args) => commands::projects::run(args).await,
        Command::Workflow(args) => commands::workflow::run(args).await,
        Command::Task(args) => commands::tasks::run(args).await,
        Command::Agent(args) => commands::agents::run(args).await,
        Command::Image(args) => commands::images::run(args).await,
        Command::Repo(args) => commands::repo::run(args),
        Command::Memory(args) => commands::search::memory(args).await,
        Command::Knowledge(args) => commands::search::knowledge(args).await,
        Command::Skill(args) => commands::skills::run(args).await,
        Command::SkillProposal(args) => commands::skill_proposals::run(args).await,
        Command::Run(args) => commands::runs::run(args).await,
        Command::Cron(args) => commands::cron::run(args).await,
        Command::Env(args) => commands::env::run(args).await,
        Command::Worktree(args) => commands::worktrees::run(args).await,
        Command::Process(args) => commands::process::run(args).await,
        Command::Config(args) => commands::config::run(args).await,
        Command::KillSwitch(args) => commands::kill_switch::run(args).await,
    }
}
