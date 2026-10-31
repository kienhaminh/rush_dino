mod api_client;
mod commands;
mod journal;
mod service;
mod tailscale;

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
    },
    /// Stop the server
    Stop,
    /// Stop and start the server
    Restart,
    /// Show whether the server is running and healthy
    Status,
    /// Install a newer release
    Upgrade {
        /// Take the newest beta release
        #[arg(long, conflicts_with = "version")]
        beta: bool,
        /// Install this release version
        #[arg(long)]
        version: Option<String>,
    },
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
    /// List, create, message and spawn chat sessions
    Sessions(commands::sessions::SessionsArgs),
    /// List, create and assign work to agents
    Agents(commands::agents::AgentsArgs),
    /// Inspect and recover durable Workflows
    Workflow(commands::workflow::WorkflowArgs),
    /// Schedule recurring work
    Cron(commands::cron::CronArgs),
    /// List, create, change and delete projects
    Projects(commands::projects::ProjectsArgs),
    /// List, create and start durable tasks
    Tasks(commands::tasks::TasksArgs),
    /// List and draft the Workflows a task phase runs
    Processes(commands::processes::ProcessesArgs),
    /// List and read a project's specs
    Specs(commands::specs::SpecsArgs),
    /// Search conversation history, memory or a project's library
    Search(commands::search::SearchArgs),
    /// Run a project branch in its own worktree and reach it at a *.localhost URL
    Env(commands::env::EnvArgs),
    /// List, install and remove skills
    Skills(commands::skills::SkillsArgs),
    /// Read or change one config.toml value on the running server
    Config(commands::config::ConfigArgs),
    /// List, start, wait for and abort runs
    Runs(commands::runs::RunsArgs),
    /// Halt or resume all autonomous work; works while the server is down
    KillSwitch(commands::kill_switch::KillSwitchArgs),
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args
        .get(1)
        .is_some_and(|word| commands::scoped::handles(word))
    {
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
        Command::Start { foreground } => commands::start::run(foreground).await,
        Command::Stop => commands::stop::run().await,
        Command::Restart => {
            commands::stop::run().await?;
            commands::start::run(false).await
        }
        Command::Status => commands::status::run().await,
        Command::Upgrade { beta, version } => commands::upgrade::run(beta, version).await,
        Command::Downgrade { version } => commands::downgrade::run(version).await,
        Command::Configure(args) => commands::configure::run(args).await,
        Command::Health => commands::health::run().await,
        Command::Doctor(args) => commands::doctor::run(args).await,
        Command::Reset => commands::reset::run().await,
        Command::Uninstall => commands::uninstall::run().await,
        Command::Sessions(args) => commands::sessions::run(args).await,
        Command::Agents(args) => commands::agents::run(args).await,
        Command::Workflow(args) => commands::workflow::run(args).await,
        Command::Cron(args) => commands::cron::run(args).await,
        Command::Projects(args) => commands::projects::run(args).await,
        Command::Tasks(args) => commands::tasks::run(args).await,
        Command::Processes(args) => commands::processes::run(args).await,
        Command::Specs(args) => commands::specs::run(args).await,
        Command::Search(args) => commands::search::run(args).await,
        Command::Env(args) => commands::env::run(args).await,
        Command::Skills(args) => commands::skills::run(args).await,
        Command::Config(args) => commands::config::run(args).await,
        Command::Runs(args) => commands::runs::run(args).await,
        Command::KillSwitch(args) => commands::kill_switch::run(args).await,
    }
}
