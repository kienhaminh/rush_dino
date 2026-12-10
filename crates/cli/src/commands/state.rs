//! `rushdino state`: move this server's whole state to another one. `export` writes an
//! encrypted bundle, `import --replace` stages one to replace this server's state at its next
//! start (the running server restarts for it) and `import --merge` one to add what this server
//! lacks, `undo` brings back the state an import changed.
//! The work itself lives in `rushdino_server::state_transfer`.
use std::{
    io::IsTerminal,
    path::{Path, PathBuf},
};

use clap::{Args, Subcommand};
use colored::Colorize;
use reqwest::Method;
use rushdino_common::{db, AppConfig, AppError, Result};
use rushdino_server::state_transfer::{
    self, BundleKey, ExportOptions, ImportMode, ImportTarget, LinkedMode, Manifest,
};
use serde_json::json;

use crate::api_client::ApiClient;

/// Shortest passphrase `export` accepts: the bundle can hold every secret of the server.
const MIN_PASSPHRASE: usize = 12;

#[derive(Args, Debug)]
pub struct StateArgs {
    #[command(subcommand)]
    pub action: StateCommand,
}

#[derive(Subcommand, Debug)]
pub enum StateCommand {
    /// Write this server's state to an encrypted bundle (asks for a passphrase)
    Export {
        /// The bundle to write (default: rushdino-state-<time>.rdstate here)
        #[arg(long)]
        out: Option<PathBuf>,
        /// Leave out API keys, bot tokens and connector sign-ins
        #[arg(long)]
        no_secrets: bool,
        /// Leave out traces and logs
        #[arg(long)]
        skip_traces: bool,
        /// Leave out Spaces linked to folders outside the RushDino home (by default one with a
        /// git remote is cloned again on the other server, any other is copied)
        #[arg(long)]
        leave_linked: bool,
    },
    /// Show what a bundle holds, without its passphrase
    Inspect {
        /// The bundle
        file: PathBuf,
        /// Output raw JSON
        #[arg(long)]
        json: bool,
    },
    /// Replace this server's state with a bundle's, or merge the bundle into it; the current
    /// state is kept for `undo`
    Import {
        /// The bundle
        file: PathBuf,
        /// Replace everything this server has
        #[arg(long, required_unless_present = "merge", conflicts_with = "merge")]
        replace: bool,
        /// Add what this server lacks; nothing it has changes
        #[arg(long)]
        merge: bool,
        /// Skip the confirmation
        #[arg(long)]
        yes: bool,
    },
    /// Bring back the state from before the last import, merge or undo
    Undo {
        /// Skip the confirmation
        #[arg(long)]
        yes: bool,
    },
    /// Whether an import waits for a restart, and what the last one did
    Status {
        /// Output raw JSON
        #[arg(long)]
        json: bool,
    },
}

pub async fn run(args: StateArgs) -> Result<()> {
    match args.action {
        StateCommand::Export {
            out,
            no_secrets,
            skip_traces,
            leave_linked,
        } => {
            export(
                out,
                ExportOptions {
                    secrets: !no_secrets,
                    traces: !skip_traces,
                    ..ExportOptions::default()
                },
                leave_linked,
            )
            .await
        }
        StateCommand::Inspect { file, json } => inspect(&file, json),
        StateCommand::Import {
            file, merge, yes, ..
        } => {
            let mode = if merge {
                ImportMode::Merge
            } else {
                ImportMode::Replace
            };
            import(&file, mode, yes).await
        }
        StateCommand::Undo { yes } => undo(yes).await,
        StateCommand::Status { json } => status(json),
    }
}

/// The home `config` was read from: the one the transfer works on.
fn home(config: &AppConfig) -> Result<PathBuf> {
    let home = rushdino_common::init::ensure_rushdino_dir()?;
    state_transfer::transfer_home(&home.join("config.toml"), &config.data_dir)
}

/// Asks for the passphrase on the terminal: never from an argument or the environment, where
/// it would stay in the shell history or the process list.
fn passphrase(confirm: bool) -> Result<String> {
    if !std::io::stdin().is_terminal() {
        return Err(AppError::Validation(
            "the passphrase is asked on a terminal; run this command in one".into(),
        ));
    }
    let mut prompt = dialoguer::Password::new().with_prompt("Passphrase");
    if confirm {
        prompt = prompt
            .with_confirmation("Repeat the passphrase", "The two passphrases differ")
            .validate_with(|text: &String| {
                if text.chars().count() >= MIN_PASSPHRASE {
                    Ok(())
                } else {
                    Err(format!("use at least {MIN_PASSPHRASE} characters"))
                }
            });
    }
    prompt
        .interact()
        .map_err(|error| AppError::Validation(format!("cannot read the passphrase: {error}")))
}

async fn export(
    out: Option<PathBuf>,
    mut options: ExportOptions,
    leave_linked: bool,
) -> Result<()> {
    let config = AppConfig::load()?;
    let home = home(&config)?;
    if !config.db_path.is_file() {
        return Err(AppError::NotFound(format!(
            "there is no database at {} to export",
            config.db_path.display()
        )));
    }
    let out = out.unwrap_or_else(|| {
        PathBuf::from(format!(
            "rushdino-state-{}.rdstate",
            chrono::Local::now().format("%Y%m%d-%H%M")
        ))
    });
    if out.exists() {
        return Err(AppError::Validation(format!(
            "{} already exists; name another file with --out",
            out.display()
        )));
    }
    println!(
        "The bundle holds {}. Pick a passphrase to encrypt it; the import asks for it.",
        if options.secrets {
            "everything, API keys and bot tokens included"
        } else {
            "everything but API keys, bot tokens and connector sign-ins"
        }
    );
    // A pool of its own on the live database: VACUUM INTO reads one consistent snapshot even
    // while the server writes.
    let pool = db::init_pool(&config.db_path).await?;
    let linked = match state_transfer::linked_spaces(&home, &pool).await {
        Ok(linked) => linked,
        Err(error) => {
            pool.close().await;
            return Err(error);
        }
    };
    if !linked.is_empty() {
        println!("Spaces linked to folders outside the RushDino home:");
    }
    for space in &linked {
        let mode = if leave_linked {
            LinkedMode::Leave
        } else {
            space.suggested
        };
        options.linked.insert(space.id.clone(), mode);
        let what = match mode {
            LinkedMode::Clone => format!(
                "cloned again from {}{}",
                space.remote.as_deref().unwrap_or_default(),
                if space.dirty {
                    " (changes not committed and pushed stay here)"
                } else {
                    ""
                }
            ),
            LinkedMode::Copy => format!("copied, {} files ({})", space.files, size(space.bytes)),
            LinkedMode::Leave => "left out".to_owned(),
        };
        println!("  {} ({}): {what}", space.name.bold(), space.path);
    }
    let key = match passphrase(true) {
        Ok(passphrase) => BundleKey::Passphrase(passphrase),
        Err(error) => {
            pool.close().await;
            return Err(error);
        }
    };
    println!("Exporting…");
    let result = state_transfer::export_bundle(
        &home,
        &pool,
        &out,
        key,
        options,
        state_transfer::server_name(),
    )
    .await;
    pool.close().await;
    let manifest = result?;
    println!("{} Wrote {}", "✔".green(), out.display().to_string().bold());
    print_manifest(&manifest);
    println!(
        "\nThis copy keeps Telegram and routines off, so this server goes on running them. On \
         the other server: {} (or {} to add it to what that server has)",
        format!("rushdino state import {} --replace", out.display()).bold(),
        "--merge".bold()
    );
    Ok(())
}

fn inspect(file: &Path, raw: bool) -> Result<()> {
    let manifest = state_transfer::inspect(file)?;
    if raw {
        let passphrase = state_transfer::needs_passphrase(file)?;
        let mut value = serde_json::to_value(&manifest).unwrap_or_default();
        value["opensWith"] = json!(if passphrase {
            "passphrase"
        } else {
            "oneTimeKey"
        });
        return super::print_json(&value);
    }
    print_manifest(&manifest);
    if !state_transfer::needs_passphrase(file)? {
        println!(
            "  {}",
            "Opens with a one-time key from RushDino Desktop, not a passphrase.".dimmed()
        );
    }
    Ok(())
}

fn print_manifest(manifest: &Manifest) {
    println!(
        "  From {} (RushDino {}, schema {}), made {}",
        manifest.server_name.bold(),
        manifest.app_version,
        manifest.schema_version,
        manifest.created_at
    );
    let counts = manifest
        .counts
        .iter()
        .map(|(kind, count)| format!("{count} {kind}"))
        .collect::<Vec<_>>()
        .join(", ");
    if !counts.is_empty() {
        println!("  Holds {counts}");
    }
    println!(
        "  {} files ({}), database {}",
        manifest.files,
        size(manifest.file_bytes),
        size(manifest.database_bytes)
    );
    println!(
        "  Secrets: {}. Traces and logs: {}.",
        if manifest.secrets { "yes" } else { "no" },
        if manifest.traces { "yes" } else { "no" }
    );
}

fn size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

async fn import(file: &Path, mode: ImportMode, yes: bool) -> Result<()> {
    let config = AppConfig::load()?;
    let home = home(&config)?;
    let manifest = state_transfer::inspect(file)?;
    if !state_transfer::needs_passphrase(file)? {
        return Err(AppError::Validation(
            "this bundle opens with the one-time key RushDino Desktop made for it; import it \
             from the desktop"
                .into(),
        ));
    }
    println!("{}", "This bundle:".bold());
    print_manifest(&manifest);
    super::confirm_destructive(
        match mode {
            ImportMode::Replace => {
                "Replace everything on this server with it? What it has now is kept, and \
                 `rushdino state undo` brings it back."
            }
            ImportMode::Merge => {
                "Merge it into this server? It adds what this server lacks and changes nothing \
                 it has; `rushdino state undo` takes the merge back out."
            }
        },
        yes,
    )?;
    let key = BundleKey::Passphrase(passphrase(false)?);
    println!("Checking and unpacking…");
    let target = ImportTarget {
        home: &home,
        database: &config.db_path,
        mode,
    };
    let staged = state_transfer::stage_import(target, file, key).await?;
    println!("{} The bundle checked out.", "✔".green());
    for note in &staged.notes {
        println!("  {} {note}", "•".dimmed());
    }
    apply_now(&config, "the import").await
}

async fn undo(yes: bool) -> Result<()> {
    let config = AppConfig::load()?;
    let home = home(&config)?;
    super::confirm_destructive(
        "Bring back the state from before the last import or merge? What this server has now is \
         kept the same way.",
        yes,
    )?;
    let backup = state_transfer::stage_undo(&home)?;
    println!(
        "{} Will bring back the state kept in {backup}.",
        "✔".green()
    );
    apply_now(&config, "it").await
}

/// Asks the running server to restart and apply what was staged, or says it waits for the next
/// start. The CLI never applies it itself: a server it cannot see may still hold the database.
async fn apply_now(config: &AppConfig, what: &str) -> Result<()> {
    let running = match ApiClient::unsigned(config) {
        Ok(client) => client
            .send(Method::GET, "/healthz", None)
            .await
            .is_ok_and(|(status, _)| (200..300).contains(&status)),
        Err(_) => false,
    };
    if running {
        super::client()?.post("/api/state/apply", json!({})).await?;
        println!(
            "The server is restarting to apply {what}. Check with {}.",
            "rushdino state status".bold()
        );
    } else {
        println!(
            "The server applies {what} when it next starts ({}, or reopen RushDino Desktop).",
            "rushdino start".bold()
        );
    }
    Ok(())
}

fn status(raw: bool) -> Result<()> {
    let config = AppConfig::load()?;
    let home = home(&config)?;
    let pending = state_transfer::is_pending(&home);
    let last = state_transfer::last_result(&home);
    if raw {
        return super::print_json(&json!({
            "schemaVersion": db::latest_schema_version(),
            "pending": pending,
            "lastResult": last,
        }));
    }
    if pending {
        println!(
            "{} An import or undo waits for the server's next start.",
            "•".yellow()
        );
    }
    match last {
        None => println!("No import has been applied on this server."),
        Some(last) => {
            let what = match last.kind.as_str() {
                "undo" => "Undo",
                "merge" => "Merge",
                _ => "Import",
            };
            if last.ok {
                println!("{} {what} applied at {}.", "✔".green(), last.at);
            } else {
                println!(
                    "{} {what} failed at {}: {}. Nothing changed.",
                    "✖".red(),
                    last.at,
                    last.error.as_deref().unwrap_or("unknown error")
                );
            }
            if let Some(manifest) = &last.manifest {
                print_manifest(manifest);
            }
            for note in &last.notes {
                println!("  {} {note}", "•".dimmed());
            }
            if let Some(backup) = last.backup.filter(|_| last.ok) {
                println!(
                    "  The state from before it is kept ({backup}); {} brings it back.",
                    "rushdino state undo".bold()
                );
            }
        }
    }
    Ok(())
}
