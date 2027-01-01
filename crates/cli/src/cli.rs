//! Command-line argument schema for the `rushdino` binary.
use clap::{Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(name = "rushdino", version, about = "RushDino local server and CLI")]
pub struct Cli {
    /// Override the RushDino server base URL (e.g. http://127.0.0.1:28848).
    #[arg(long, global = true)]
    pub url: Option<String>,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Initialize the RushDino home directory, config, and operator API secret.
    Init,
    /// Start the RushDino server (background service by default, or foreground with -f).
    Start {
        /// Run in the foreground instead of managing the OS background service.
        #[arg(short, long)]
        foreground: bool,
    },
    /// Run the RushDino server in foreground dev mode (auto-resets SQLite on migration conflict).
    Dev {
        /// Wipe the existing SQLite database before starting.
        #[arg(long)]
        fresh: bool,
    },
    /// Stop the RushDino background service.
    Stop,
    /// Restart the RushDino background service.
    Restart,
    /// Show background service state and server health.
    Status {
        /// Emit machine-readable JSON instead of human-readable text.
        #[arg(long)]
        json: bool,
    },
    /// Send a message to the running RushDino server and print the reply.
    Chat {
        /// Message text to send (joined with spaces).
        #[arg(required = true)]
        message: Vec<String>,
        /// Optional conversation id (defaults to the main conversation).
        #[arg(short, long)]
        conversation: Option<String>,
    },
}
