//! `rushdino init` — initializes `~/.rushdino`, default config, and operator API secret.
use rushdino_common::{CredentialsConfig, Result, init};

pub fn run() -> Result<()> {
    let home = init::ensure_rushdino_dir()?;
    let _ = CredentialsConfig::ensure_api_secret_at(&home.join("credentials.toml"))?;
    println!("Initialized RushDino at {}", home.display());
    Ok(())
}
