//! The `[data]` step: the database a prototype works on instead of the source checkout's.
//!
//! `sqlite-copy` writes a consistent copy (`VACUUM INTO`) of the repository's SQLite file into
//! the worktree, so it goes with the worktree. `postgres-template` clones a template database on
//! the local Postgres as `rushdino_env_<id>` with `createdb`, run by the server outside any
//! fence; `remove` drops it. The admin URL comes only from the server's `DATABASE_ADMIN_URL`
//! and reaches `createdb`/`dropdb` as `PG*` variables, never on their command line.
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    process::Stdio,
    str::FromStr,
    time::Duration,
};

use sqlx::{
    sqlite::{SqliteConnectOptions, SqliteJournalMode},
    ConnectOptions,
};

use rushdino_common::{AppError, Result};

#[cfg(test)]
#[path = "data_tests.rs"]
mod tests;

/// The server variable holding the URL `createdb` and `dropdb` connect with.
pub(crate) const ADMIN_URL_VAR: &str = "DATABASE_ADMIN_URL";
/// How long a copy waits for a writer holding the source file.
const BUSY_TIMEOUT: Duration = Duration::from_secs(10);
/// How long `createdb` or `dropdb` may take.
const PG_TIMEOUT: Duration = Duration::from_secs(120);

/// The database `postgres-template` creates for an environment.
pub(crate) fn database_name(id: &str) -> String {
    format!("rushdino_env_{id}")
}

/// Refuses a `sqlite-copy` source that leaves the repository through a symlink.
pub(crate) fn check_inside(repository: &Path, source: &Path) -> Result<()> {
    let path = repository.join(source);
    let (Ok(root), Ok(resolved)) = (repository.canonicalize(), path.canonicalize()) else {
        return Err(AppError::Validation(format!(
            "[data] source {} does not exist in the repository",
            source.display()
        )));
    };
    if !resolved.starts_with(&root) {
        return Err(AppError::Validation(format!(
            "[data] source {} resolves outside the repository",
            source.display()
        )));
    }
    Ok(())
}

/// Copies the SQLite database at `source` to `target` as one consistent snapshot, replacing a
/// file the worktree already has there (a committed database) and its journal.
pub(crate) async fn copy_sqlite(source: &Path, target: &Path) -> Result<()> {
    if !source.is_file() {
        return Err(AppError::Validation(format!(
            "[data] source {} does not exist in the project folder",
            source.display()
        )));
    }
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let mut name = target.as_os_str().to_owned();
        name.push(suffix);
        let path = PathBuf::from(name);
        if path.exists() {
            std::fs::remove_file(&path)?;
        }
    }
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let copied = async {
        let mut connection = SqliteConnectOptions::new()
            .filename(source)
            .read_only(true)
            .busy_timeout(BUSY_TIMEOUT)
            .journal_mode(SqliteJournalMode::Wal)
            .connect()
            .await?;
        sqlx::query("VACUUM INTO ?")
            .bind(target.to_string_lossy().into_owned())
            .execute(&mut connection)
            .await?;
        Ok::<_, sqlx::Error>(())
    }
    .await;
    let Err(error) = copied else {
        return Ok(());
    };
    tracing::warn!(%error, "sqlx could not copy the database; trying /usr/bin/sqlite3");
    let quoted = target.to_string_lossy().replace('\'', "''");
    let output = tokio::process::Command::new("/usr/bin/sqlite3")
        .arg("-readonly")
        .arg(source)
        .arg(format!(".timeout {}", BUSY_TIMEOUT.as_millis()))
        .arg(format!("VACUUM INTO '{quoted}'"))
        .stdin(Stdio::null())
        .output()
        .await?;
    if !output.status.success() {
        return Err(AppError::Validation(format!(
            "[data] copying {} failed: {error}; sqlite3: {}",
            source.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(())
}

/// A local Postgres the server administers, from `DATABASE_ADMIN_URL`.
#[derive(Clone)]
pub(crate) struct AdminUrl {
    user: String,
    password: Option<String>,
    /// The encoded `user[:password]` of the URL, reused in environment URLs.
    userinfo: String,
    port: u16,
}

impl std::fmt::Debug for AdminUrl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AdminUrl")
            .field("user", &self.user)
            .field("port", &self.port)
            .finish_non_exhaustive()
    }
}

impl AdminUrl {
    /// Accepts only a TCP loopback server: services reach Postgres through the fence's
    /// `localhost` TCP rule, not its unix socket.
    pub(crate) fn parse(text: &str) -> Result<Self> {
        let refused = |why: &str| {
            AppError::Validation(format!(
                "{ADMIN_URL_VAR} must be postgres://user[:password]@127.0.0.1[:port]/...; {why}"
            ))
        };
        let url = url::Url::parse(text).map_err(|_| refused("it is not a URL"))?;
        if !matches!(url.scheme(), "postgres" | "postgresql") {
            return Err(refused("the scheme is not postgres"));
        }
        // `postgres` is not a special scheme, so `url` keeps its host as opaque text.
        let loopback = url.host_str().is_some_and(|host| {
            host == "localhost"
                || host
                    .trim_start_matches('[')
                    .trim_end_matches(']')
                    .parse::<std::net::IpAddr>()
                    .is_ok_and(|ip| ip.is_loopback())
        });
        if !loopback {
            return Err(refused("the host is not loopback"));
        }
        if url.username().is_empty() {
            return Err(refused("it names no user"));
        }
        let user = decode(url.username());
        let password = url.password().map(decode);
        let userinfo = match url.password() {
            Some(password) => format!("{}:{password}", url.username()),
            None => url.username().to_owned(),
        };
        Ok(Self {
            user,
            password,
            userinfo,
            port: url.port().unwrap_or(5432),
        })
    }

    /// Reads `DATABASE_ADMIN_URL` from the server's environment.
    pub(crate) fn from_server() -> Result<Self> {
        let text = std::env::var(ADMIN_URL_VAR).map_err(|_| {
            AppError::Validation(format!(
                "[data] postgres-template needs {ADMIN_URL_VAR} in the server's environment"
            ))
        })?;
        Self::parse(&text)
    }

    /// The URL services and sessions use for `database`.
    pub(crate) fn database_url(&self, database: &str) -> String {
        format!(
            "postgres://{}@127.0.0.1:{}/{database}",
            self.userinfo, self.port
        )
    }

    /// The `PG*` variables `createdb` and `dropdb` connect with.
    fn variables(&self) -> Vec<(&'static str, String)> {
        let mut vars = vec![
            ("PGHOST", "127.0.0.1".to_owned()),
            ("PGPORT", self.port.to_string()),
            ("PGUSER", self.user.clone()),
            ("PGDATABASE", "postgres".to_owned()),
        ];
        if let Some(password) = &self.password {
            vars.push(("PGPASSWORD", password.clone()));
        }
        vars
    }
}

fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            if let Ok(byte) = u8::from_str_radix(&text[index + 1..index + 3], 16) {
                out.push(byte);
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The directory holding `createdb` and `dropdb`: `PATH`, then Homebrew and Postgres.app.
pub(crate) fn find_bin_dir(path: Option<OsString>, extra: &[PathBuf]) -> Option<PathBuf> {
    let from_path = path
        .map(|path| std::env::split_paths(&path).collect::<Vec<_>>())
        .unwrap_or_default();
    from_path
        .into_iter()
        .chain(extra.iter().cloned())
        .find(|dir| executable(&dir.join("createdb")) && executable(&dir.join("dropdb")))
}

/// Homebrew's `postgresql@N` kegs, newest first, then its shared bin and Postgres.app.
pub(crate) fn well_known_bin_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    for prefix in ["/opt/homebrew/opt", "/usr/local/opt"] {
        let Ok(entries) = std::fs::read_dir(prefix) else {
            continue;
        };
        let mut kegs: Vec<(u32, PathBuf)> = entries
            .filter_map(|entry| {
                let entry = entry.ok()?;
                let name = entry.file_name().into_string().ok()?;
                let version = name.strip_prefix("postgresql@")?;
                Some((u32::from_str(version).ok()?, entry.path().join("bin")))
            })
            .collect();
        kegs.sort_by_key(|b| std::cmp::Reverse(b.0));
        dirs.extend(kegs.into_iter().map(|(_, dir)| dir));
    }
    dirs.extend(
        [
            "/opt/homebrew/bin",
            "/usr/local/bin",
            "/Applications/Postgres.app/Contents/Versions/latest/bin",
        ]
        .map(PathBuf::from),
    );
    dirs
}

fn executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

/// `createdb -T <template> <database>`.
pub(crate) async fn create_database(
    bin: &Path,
    admin: &AdminUrl,
    template: &str,
    database: &str,
) -> Result<()> {
    run_pg(bin, "createdb", admin, &["-T", template, database]).await
}

/// `dropdb --if-exists <database>`.
pub(crate) async fn drop_database(bin: &Path, admin: &AdminUrl, database: &str) -> Result<()> {
    run_pg(bin, "dropdb", admin, &["--if-exists", database]).await
}

async fn run_pg(bin: &Path, program: &str, admin: &AdminUrl, args: &[&str]) -> Result<()> {
    let mut command = tokio::process::Command::new(bin.join(program));
    command
        .args(args)
        .env_clear()
        .envs(
            super::supervised::PASSED
                .iter()
                .filter_map(|name| Some((*name, std::env::var_os(name)?))),
        )
        .envs(admin.variables())
        .stdin(Stdio::null())
        .kill_on_drop(true);
    let output = tokio::time::timeout(PG_TIMEOUT, command.output())
        .await
        .map_err(|_| {
            AppError::Validation(format!(
                "{program} did not finish within {}s",
                PG_TIMEOUT.as_secs()
            ))
        })??;
    if output.status.success() {
        return Ok(());
    }
    Err(AppError::Validation(format!(
        "{program} {} exited with {}: {}",
        args.join(" "),
        output.status,
        String::from_utf8_lossy(&output.stderr).trim()
    )))
}
