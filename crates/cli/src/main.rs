mod api_client;
mod commands;
mod journal;
mod service;
mod updater;

use clap::{Parser, Subcommand};

use rushdino_common::{config::API_SECRET_ENV, AppError, Result};

#[derive(Parser, Debug)]
#[command(name = "rushdino", version, about = "RushDino local AI agent platform")]
struct Cli {
    /// Target a saved remote server profile (by name, id, "active") or HTTPS URL (also RUSHDINO_SERVER)
    #[arg(long, global = true, value_name = "TARGET")]
    server: Option<String>,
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
    /// Internal desktop bridge for starting or connecting to the local user service.
    #[command(hide = true)]
    DesktopService,
    /// Stop the server
    Stop,
    /// Stop and start the server
    Restart,
    /// Show whether the server is running and healthy
    Status,
    /// Approve or manage RushDino Desktop pairing requests
    Pair(commands::pair::PairArgs),
    /// Make a one-time code that connects one more RushDino Desktop to this server
    ConnectCode(commands::devices::ConnectCodeArgs),
    /// List, rename or revoke the desktops connected to this server
    #[command(alias = "device")]
    Devices(commands::devices::DevicesArgs),
    /// Read the security log and the network hosts bots reached
    Security(commands::security::SecurityArgs),
    /// Move this server's whole state to another server: export, import, undo
    State(commands::state::StateArgs),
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
    #[command(alias = "update")]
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
    Reset(commands::reset::ResetArgs),
    /// Stop the service and delete ~/.rushdino
    Uninstall(commands::uninstall::UninstallArgs),
    /// Conversations: list, get, history, reset, export and search past conversations
    #[command(aliases = ["sessions", "conversation", "conversations"])]
    Session(commands::sessions::SessionsArgs),
    /// Bots: list, get, create, update, assign work and delete
    #[command(aliases = ["agents", "bot", "bots"])]
    Agent(commands::agents::AgentsArgs),
    /// Groups: list, inspect, post messages, stop turns and create tasks
    #[command(alias = "groups")]
    Group(commands::groups::GroupsArgs),
    /// Board tasks: list, create, update, dispatch and delete Kanban cards
    #[command(alias = "tasks")]
    Task(commands::tasks::TaskArgs),
    /// Recurring routines (agent loops): list, get, create, update, delete, trigger and view runs
    #[command(aliases = ["routines", "loop", "loops"])]
    Routine(commands::routines::RoutinesArgs),
    /// Outside channels: list, get, update and read messages
    #[command(alias = "channels")]
    Channel(commands::channels::ChannelsArgs),
    /// Provider profiles: list, delete and inspect models
    #[command(alias = "profiles")]
    Profile(commands::profiles::ProfilesArgs),
    /// Generate images
    #[command(alias = "images")]
    Image(commands::images::ImageArgs),
    /// Search memory files and Observations
    Memory(commands::search::MemoryArgs),
    /// Skills: list, install and remove
    #[command(alias = "skills")]
    Skill(commands::skills::SkillsArgs),
    /// Inspect the desktop Space catalog
    #[command(alias = "spaces")]
    Space(commands::spaces::SpaceArgs),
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
    let mut builder = tokio::runtime::Builder::new_multi_thread();
    let runtime = match builder.enable_all().build() {
        Ok(runtime) => runtime,
        Err(err) => {
            eprintln!("rushdino error: cannot start the async runtime: {err}");
            std::process::exit(1);
        }
    };
    let result = runtime.block_on(run(api_secret.clone(), parent_lifeline));
    // Tasks the server left behind end here, before a restart starts it again.
    runtime.shutdown_timeout(std::time::Duration::from_secs(5));
    if let Err(err) = result {
        eprintln!("rushdino error: {err}");
        std::process::exit(1);
    }
    if is_foreground_start(&args) && rushdino_server::restart_requested() {
        restart_server(&args, api_secret, parent_lifeline);
    }
}

/// Starts the server again after it stopped to apply an imported state, with the secret and
/// lifeline it was started with. On Unix the process replaces itself, so whatever runs it (the
/// desktop app, a service manager, a container) sees no exit; elsewhere it runs a new process
/// and exits with its status.
fn restart_server(args: &[String], api_secret: Option<String>, parent_lifeline: bool) -> ! {
    let exe = match std::env::current_exe() {
        Ok(exe) => binary_on_disk(exe),
        Err(err) => {
            eprintln!("rushdino error: cannot find this binary to restart: {err}");
            std::process::exit(1);
        }
    };
    let mut command = std::process::Command::new(exe);
    command.args(&args[1..]);
    if let Some(secret) = api_secret {
        command.env(API_SECRET_ENV, secret);
    }
    if parent_lifeline {
        command.env(rushdino_server::parent_lifeline::PARENT_LIFELINE_ENV, "1");
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        let err = command.exec();
        eprintln!("rushdino error: cannot restart the server: {err}");
        std::process::exit(1);
    }
    #[cfg(not(unix))]
    match command.status() {
        Ok(status) => std::process::exit(status.code().unwrap_or(1)),
        Err(err) => {
            eprintln!("rushdino error: cannot restart the server: {err}");
            std::process::exit(1);
        }
    }
}

/// The binary to start again. On Linux a binary replaced on disk while it ran (a rebuild or an
/// update) reads as `<path> (deleted)`; the new file at `<path>` is the one to run.
fn binary_on_disk(exe: std::path::PathBuf) -> std::path::PathBuf {
    if exe.exists() {
        return exe;
    }
    exe.to_str()
        .and_then(|text| text.strip_suffix(" (deleted)"))
        .map(std::path::PathBuf::from)
        .filter(|path| path.exists())
        .unwrap_or(exe)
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
    api_client::set_cli_server_override(cli.server)?;
    let has_remote_target = api_client::active_server_target().is_some();
    let is_local_only = matches!(
        &cli.command,
        Command::Init(_)
            | Command::Start { .. }
            | Command::DesktopService
            | Command::Stop
            | Command::Restart
            | Command::Status
            | Command::State(_)
            | Command::Updates(_)
            | Command::Configure(_)
            | Command::Reset(_)
            | Command::Uninstall(_)
            | Command::Upgrade { .. }
            | Command::Downgrade { .. }
    ) || matches!(&cli.command, Command::Doctor(args) if args.remote);
    if has_remote_target && is_local_only {
        return Err(AppError::Validation(
            "--server / RUSHDINO_SERVER / RUSHDINO_URL cannot be used with local-only commands"
                .into(),
        ));
    }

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
        Command::DesktopService => commands::start::desktop_service(),
        Command::Stop => commands::stop::run().await,
        Command::Restart => {
            commands::stop::run().await?;
            commands::start::run(false, None, false).await
        }
        Command::Status => commands::status::run().await,
        Command::Pair(args) => commands::pair::run(args).await,
        Command::ConnectCode(args) => commands::devices::connect_code(args).await,
        Command::Devices(args) => commands::devices::run(args).await,
        Command::Security(args) => commands::security::run(args).await,
        Command::State(args) => commands::state::run(args).await,
        Command::Updates(args) => commands::updates::run(args).await,
        Command::Upgrade { beta, version } => commands::upgrade::run(beta, version).await,
        Command::Downgrade { version } => commands::downgrade::run(version).await,
        Command::Configure(args) => commands::configure::run(args).await,
        Command::Health => commands::health::run().await,
        Command::Capabilities(args) => commands::capabilities::run(args).await,
        Command::Doctor(args) => commands::doctor::run(args).await,
        Command::Reset(args) => commands::reset::run(args).await,
        Command::Uninstall(args) => commands::uninstall::run(args).await,
        Command::Session(args) => commands::sessions::run(args).await,
        Command::Agent(args) => commands::agents::run(args).await,
        Command::Group(args) => commands::groups::run(args).await,
        Command::Task(args) => commands::tasks::run(args).await,
        Command::Routine(args) => commands::routines::run(args).await,
        Command::Channel(args) => commands::channels::run(args).await,
        Command::Profile(args) => commands::profiles::run(args).await,
        Command::Image(args) => commands::images::run(args).await,
        Command::Memory(args) => commands::search::memory(args).await,
        Command::Skill(args) => commands::skills::run(args).await,
        Command::Space(args) => commands::spaces::run(args).await,
        Command::Run(args) => commands::runs::run(args).await,
        Command::Process(args) => commands::process::run(args).await,
        Command::Config(args) => commands::config::run(args).await,
        Command::Inspect(args) => commands::inspect::run(args).await,
    }
}

#[cfg(test)]
mod tests {
    use super::binary_on_disk;

    #[test]
    fn a_binary_replaced_while_it_ran_restarts_from_its_new_file() {
        let dir = tempfile::tempdir().unwrap();
        let binary = dir.path().join("rushdino");
        std::fs::write(&binary, b"new build").unwrap();
        let deleted = dir.path().join("rushdino (deleted)");
        assert_eq!(binary_on_disk(deleted), binary);
        assert_eq!(binary_on_disk(binary.clone()), binary);
        let gone = dir.path().join("gone (deleted)");
        assert_eq!(binary_on_disk(gone.clone()), gone);
    }
}
