//! CLI fixtures (ADR 0055): what a Trial answers for a `rushdino` command instead of the
//! server, and the record of every such call. The Trial's `bash` tool and the CLI's trial
//! mode are adapters over [`TrialCli::answer`]; a call no fixture matches fails closed.
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use rushdino_common::{AppError, Result};

/// Set in a Trial's shell to its CLI directory; the `rushdino` binary then answers from the
/// fixtures there instead of calling the server.
pub const TRIAL_CLI_ENV: &str = "RUSHDINO_TRIAL_CLI";
/// The exit code of a call no fixture matches.
pub const NO_FIXTURE_EXIT: i32 = 1;

const FIXTURES_FILE: &str = "fixtures.json";
const CALLS_FILE: &str = "calls.jsonl";
const BIN: &str = "rushdino";

/// How a fixture's command is compared with a call's words, after `--flag=value` is split
/// into `--flag value`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CliMatch {
    /// The same words.
    Exact,
    /// The call starts with the fixture's words.
    Prefix,
    /// The fixture's words appear in the call in order; other words may sit between them.
    #[default]
    Args,
}

/// A recorded answer for the `rushdino` commands that match `command`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "RawCliFixture", into = "RawCliFixture")]
pub struct CliFixture {
    pub command: String,
    pub mode: CliMatch,
    /// Printed as is when a string, as compact JSON otherwise.
    pub stdout: Value,
    pub stderr: String,
    pub exit_code: i32,
    /// The Trial reports this fixture under `missed` when no call matched it.
    pub expect: bool,
    /// Answers at most this many calls; later ones fall through to the next matching fixture.
    pub times: Option<u32>,
    words: Vec<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawCliFixture {
    command: String,
    #[serde(default, rename = "match", skip_serializing_if = "is_default_match")]
    mode: CliMatch,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    stdout: Value,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    stderr: String,
    #[serde(default, skip_serializing_if = "is_zero")]
    exit_code: i32,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    expect: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    times: Option<u32>,
}

fn is_default_match(mode: &CliMatch) -> bool {
    *mode == CliMatch::default()
}

fn is_zero(code: &i32) -> bool {
    *code == 0
}

impl TryFrom<RawCliFixture> for CliFixture {
    type Error = String;

    fn try_from(raw: RawCliFixture) -> std::result::Result<Self, String> {
        let words = match split_words(&raw.command).as_deref() {
            Some([bin, rest @ ..]) if bin == BIN && !rest.is_empty() => normalize(rest),
            _ => {
                return Err(format!(
                    "CLI fixture command `{}` must be `rushdino` followed by plain words",
                    raw.command
                ))
            }
        };
        if raw.times == Some(0) {
            return Err(format!(
                "CLI fixture `{}`: times must be at least 1",
                raw.command
            ));
        }
        if !(0..=255).contains(&raw.exit_code) {
            return Err(format!(
                "CLI fixture `{}`: exitCode must be 0 to 255",
                raw.command
            ));
        }
        Ok(Self {
            command: raw.command,
            mode: raw.mode,
            stdout: raw.stdout,
            stderr: raw.stderr,
            exit_code: raw.exit_code,
            expect: raw.expect,
            times: raw.times,
            words,
        })
    }
}

impl From<CliFixture> for RawCliFixture {
    fn from(fixture: CliFixture) -> Self {
        Self {
            command: fixture.command,
            mode: fixture.mode,
            stdout: fixture.stdout,
            stderr: fixture.stderr,
            exit_code: fixture.exit_code,
            expect: fixture.expect,
            times: fixture.times,
        }
    }
}

impl CliFixture {
    /// Whether a call with `argv` (the words after `rushdino`) matches.
    pub fn matches(&self, argv: &[String]) -> bool {
        let call = normalize(argv);
        match self.mode {
            CliMatch::Exact => call == self.words,
            CliMatch::Prefix => call.starts_with(&self.words),
            CliMatch::Args => {
                let mut rest = call.iter();
                self.words.iter().all(|word| rest.any(|c| c == word))
            }
        }
    }

    fn stdout_text(&self) -> String {
        match &self.stdout {
            Value::Null => String::new(),
            Value::String(text) if text.is_empty() || text.ends_with('\n') => text.clone(),
            Value::String(text) => format!("{text}\n"),
            json => format!("{json}\n"),
        }
    }
}

/// What a `rushdino` call prints and exits with inside a Trial.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliReply {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: i32,
}

/// One `rushdino` call a Trial made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CliCall {
    /// The call as a shell command line.
    pub command: String,
    /// The words after `rushdino`.
    pub argv: Vec<String>,
    /// The index of the fixture that answered; `None` for a call that failed closed.
    pub fixture: Option<usize>,
    pub exit_code: i32,
}

/// The CLI calls of a Trial and the expected fixtures no call matched.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CliRecord {
    pub calls: Vec<CliCall>,
    /// Commands of `expect` fixtures the agent never ran.
    pub missed: Vec<String>,
}

/// The reply to `argv` from the first matching fixture that has not used up its `times`
/// over the `earlier` calls, and the call to record.
pub fn reply(fixtures: &[CliFixture], earlier: &[CliCall], argv: &[String]) -> (CliReply, CliCall) {
    let command = display(argv);
    let used = |index: usize| earlier.iter().filter(|c| c.fixture == Some(index)).count();
    let found = fixtures.iter().enumerate().find(|(index, fixture)| {
        fixture.matches(argv)
            && fixture
                .times
                .is_none_or(|times| used(*index) < times as usize)
    });
    let reply = match found {
        Some((_, fixture)) => CliReply {
            stdout: fixture.stdout_text(),
            stderr: fixture.stderr.clone(),
            exit_code: fixture.exit_code,
        },
        None => miss(&format!(
            "no CLI fixture of this Trial matches `{command}`; a Trial never reaches the RushDino server"
        )),
    };
    let call = CliCall {
        command,
        argv: argv.to_vec(),
        fixture: found.map(|(index, _)| index),
        exit_code: reply.exit_code,
    };
    (reply, call)
}

/// The record of `calls` against `fixtures`.
pub fn record(fixtures: &[CliFixture], calls: Vec<CliCall>) -> CliRecord {
    let missed = fixtures
        .iter()
        .filter(|fixture| fixture.expect && !calls.iter().any(|c| fixture.matches(&c.argv)))
        .map(|fixture| fixture.command.clone())
        .collect();
    CliRecord { calls, missed }
}

fn miss(reason: &str) -> CliReply {
    CliReply {
        stdout: String::new(),
        stderr: format!("rushdino: {reason}\n"),
        exit_code: NO_FIXTURE_EXIT,
    }
}

/// A Trial's CLI directory under its home: the fixtures, the call log, and `bin/rushdino`,
/// which the Trial's shell finds first on `PATH`.
pub struct TrialCli {
    dir: PathBuf,
}

impl TrialCli {
    pub fn dir_in(home: &Path) -> PathBuf {
        home.join("cli")
    }

    pub fn open(dir: &Path) -> Self {
        Self {
            dir: dir.to_path_buf(),
        }
    }

    /// Writes the fixtures and the `rushdino` shim: a link to `binary`, which answers in its
    /// trial mode, or without one a script that refuses every call.
    pub fn prepare(home: &Path, fixtures: &[CliFixture], binary: Option<&Path>) -> Result<Self> {
        let cli = Self::open(&Self::dir_in(home));
        let bin = cli.bin_dir();
        fs::create_dir_all(&bin)?;
        let json = serde_json::to_vec(fixtures).map_err(|e| AppError::Agent(e.to_string()))?;
        fs::write(cli.dir.join(FIXTURES_FILE), json)?;
        let shim = bin.join(BIN);
        match binary {
            #[cfg(unix)]
            Some(binary) => std::os::unix::fs::symlink(binary, &shim)?,
            _ => write_refusing_shim(&shim)?,
        }
        Ok(cli)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn bin_dir(&self) -> PathBuf {
        self.dir.join("bin")
    }

    /// Answers `argv` from the fixtures and appends the call to the log. Unreadable fixtures
    /// fail the call closed.
    pub fn answer(&self, argv: &[String]) -> CliReply {
        let (fixtures, earlier) = match self.fixtures().and_then(|f| Ok((f, self.calls()?))) {
            Ok(loaded) => loaded,
            Err(error) => {
                return miss(&format!(
                    "this Trial's CLI fixtures are unreadable: {error}"
                ))
            }
        };
        let (reply, call) = reply(&fixtures, &earlier, argv);
        if let Err(error) = self.append(&call) {
            return miss(&format!("this Trial's CLI call log is unwritable: {error}"));
        }
        reply
    }

    /// The record of every call so far against the fixtures.
    pub fn record(&self) -> Result<CliRecord> {
        Ok(record(&self.fixtures()?, self.calls()?))
    }

    fn calls(&self) -> Result<Vec<CliCall>> {
        match fs::read_to_string(self.dir.join(CALLS_FILE)) {
            Ok(text) => text
                .lines()
                .filter(|line| !line.trim().is_empty())
                .map(|line| {
                    serde_json::from_str(line)
                        .map_err(|e| AppError::Agent(format!("CLI call log decode: {e}")))
                })
                .collect(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(error) => Err(error.into()),
        }
    }

    fn fixtures(&self) -> Result<Vec<CliFixture>> {
        let bytes = fs::read(self.dir.join(FIXTURES_FILE))?;
        serde_json::from_slice(&bytes).map_err(|e| AppError::Agent(format!("CLI fixtures: {e}")))
    }

    fn append(&self, call: &CliCall) -> Result<()> {
        let mut line = serde_json::to_vec(call).map_err(|e| AppError::Agent(e.to_string()))?;
        line.push(b'\n');
        fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.dir.join(CALLS_FILE))?
            .write_all(&line)?;
        Ok(())
    }
}

fn write_refusing_shim(path: &Path) -> Result<()> {
    fs::write(
        path,
        "#!/bin/sh\necho 'rushdino: no CLI fixture runner in this Trial; a Trial never reaches the RushDino server' >&2\nexit 1\n",
    )?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755))?;
    }
    Ok(())
}

/// The `rushdino` binary a Trial's shim links to: this process when it is the CLI, else
/// the CLI beside it, else the one on `PATH`.
pub fn cli_binary() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    if exe.file_name().is_some_and(|name| name == BIN) {
        return Some(exe);
    }
    let sibling = exe.with_file_name(BIN);
    if sibling.is_file() {
        return Some(sibling);
    }
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|dir| dir.join(BIN))
        .find(|path| path.is_file())
}

/// The words after `rushdino` when `command` is one plain `rushdino` call (by any path) with
/// no pipes, redirections, substitutions or other shell syntax.
pub fn direct_invocation(command: &str) -> Option<Vec<String>> {
    let words = split_words(command)?;
    let (bin, rest) = words.split_first()?;
    (Path::new(bin).file_name()? == BIN).then(|| rest.to_vec())
}

/// Shell words of `command`, or `None` when it uses anything beyond words and quotes.
fn split_words(command: &str) -> Option<Vec<String>> {
    const SPECIAL: &str = "|&;<>()$`*?[]{}~#!\n";
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut chars = command.chars();
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' => words.extend(word.take()),
            '\'' => {
                let current = word.get_or_insert_with(String::new);
                loop {
                    match chars.next()? {
                        '\'' => break,
                        c => current.push(c),
                    }
                }
            }
            '"' => {
                let current = word.get_or_insert_with(String::new);
                loop {
                    match chars.next()? {
                        '"' => break,
                        '$' | '`' => return None,
                        '\\' => match chars.next()? {
                            c @ ('"' | '\\') => current.push(c),
                            c => {
                                current.push('\\');
                                current.push(c);
                            }
                        },
                        c => current.push(c),
                    }
                }
            }
            '\\' => match chars.next()? {
                '\n' => return None,
                c => word.get_or_insert_with(String::new).push(c),
            },
            c if SPECIAL.contains(c) => return None,
            c => word.get_or_insert_with(String::new).push(c),
        }
    }
    words.extend(word);
    Some(words)
}

fn normalize(words: &[String]) -> Vec<String> {
    words
        .iter()
        .flat_map(|word| match word.split_once('=') {
            Some((flag, value)) if flag.starts_with("--") => {
                vec![flag.to_owned(), value.to_owned()]
            }
            _ => vec![word.clone()],
        })
        .collect()
}

fn display(argv: &[String]) -> String {
    std::iter::once(BIN.to_owned())
        .chain(argv.iter().map(|word| quote(word)))
        .collect::<Vec<_>>()
        .join(" ")
}

fn quote(word: &str) -> String {
    let plain = !word.is_empty()
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./:=@,+%".contains(c));
    if plain {
        word.to_owned()
    } else {
        format!("'{}'", word.replace('\'', r"'\''"))
    }
}

#[cfg(test)]
#[path = "cli_fixtures_tests.rs"]
mod tests;
