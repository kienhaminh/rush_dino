//! Read-only Git plumbing for a project folder's own repository. Git runs
//! with a cleared environment, no system or global config, no hooks,
//! fsmonitor or optional locks, and only commands that never apply
//! attributes, filters or write the index.
use std::{
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use rushdino_common::commands::{CommandError, ErrorCode};
use sha1::Digest as _;

const TIMEOUT: Duration = Duration::from_secs(30);
const MAX_LISTING: usize = 64 * 1024 * 1024;

pub(crate) struct Repo {
    git_dir: PathBuf,
    work_tree: PathBuf,
}

pub(crate) struct TreeEntry {
    pub mode: String,
    pub oid: String,
    pub size: Option<u64>,
    pub path: Result<String, String>,
}

fn failed(message: &str) -> CommandError {
    CommandError::new(ErrorCode::ExecutionFailed, message.to_owned())
}

/// The Git object id of `bytes` in a repository using `oid_len` hex digits.
pub(crate) fn blob_oid(bytes: &[u8], oid_len: usize) -> String {
    let header = format!("blob {}\0", bytes.len());
    if oid_len == 64 {
        let mut hasher = sha2::Sha256::new();
        sha2::Digest::update(&mut hasher, header.as_bytes());
        sha2::Digest::update(&mut hasher, bytes);
        hex::encode(sha2::Digest::finalize(hasher))
    } else {
        let mut hasher = sha1::Sha1::new();
        hasher.update(header.as_bytes());
        hasher.update(bytes);
        hex::encode(hasher.finalize())
    }
}

fn wait_bounded(
    mut child: Child,
    stdout: std::thread::JoinHandle<Vec<u8>>,
) -> Option<(bool, Vec<u8>)> {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some((status.success(), stdout.join().ok()?)),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

impl Repo {
    /// The repository whose `.git` entry sits directly in `root`; a folder
    /// without one is never inspected through a parent repository.
    pub fn at(root: &Path) -> Option<Self> {
        let dot_git = root.join(".git");
        let meta = std::fs::symlink_metadata(&dot_git).ok()?;
        (meta.is_dir() || meta.is_file()).then(|| Self {
            git_dir: dot_git,
            work_tree: root.to_path_buf(),
        })
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new("git");
        command
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", "/nonexistent")
            .env("XDG_CONFIG_HOME", "/nonexistent")
            .env("LC_ALL", "C")
            .env("GIT_DIR", &self.git_dir)
            .env("GIT_WORK_TREE", &self.work_tree)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_NO_REPLACE_OBJECTS", "1")
            .env("GIT_ATTR_NOSYSTEM", "1")
            .current_dir(&self.work_tree)
            .args([
                "-c",
                "core.fsmonitor=false",
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "core.untrackedCache=false",
                "-c",
                "core.quotePath=false",
            ])
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        command
    }

    /// Stdout of a successful run, or `None` when git exits non-zero.
    fn run(&self, args: &[&str]) -> Result<Option<Vec<u8>>, CommandError> {
        let mut child = self
            .command(args)
            .spawn()
            .map_err(|_| failed("git is not available to inspect the repository"))?;
        let mut stdout = child.stdout.take().expect("piped stdout");
        let reader = std::thread::spawn(move || {
            let mut out = Vec::new();
            let _ = (&mut stdout)
                .take(MAX_LISTING as u64 + 1)
                .read_to_end(&mut out);
            let _ = std::io::copy(&mut stdout, &mut std::io::sink());
            out
        });
        let (ok, out) =
            wait_bounded(child, reader).ok_or_else(|| failed("git did not finish in time"))?;
        if out.len() > MAX_LISTING {
            return Err(CommandError::new(
                ErrorCode::LimitExceeded,
                "the repository listing exceeds its bound",
            ));
        }
        Ok(ok.then_some(out))
    }

    /// The HEAD commit, or `None` for a repository without commits.
    pub fn head(&self) -> Result<Option<String>, CommandError> {
        Ok(self
            .run(&["rev-parse", "--verify", "-q", "HEAD^{commit}"])?
            .map(|out| String::from_utf8_lossy(&out).trim().to_owned()))
    }

    pub fn branch(&self) -> Result<Option<String>, CommandError> {
        Ok(self
            .run(&["symbolic-ref", "-q", "--short", "HEAD"])?
            .map(|out| String::from_utf8_lossy(&out).trim().to_owned()))
    }

    pub fn tree(&self, commit: &str) -> Result<Vec<TreeEntry>, CommandError> {
        let out = self
            .run(&["ls-tree", "-r", "-z", "-l", "--full-tree", commit])?
            .ok_or_else(|| failed("git could not list the HEAD tree"))?;
        let mut entries = Vec::new();
        for record in out.split(|b| *b == 0).filter(|r| !r.is_empty()) {
            let tab = record
                .iter()
                .position(|b| *b == b'\t')
                .ok_or_else(|| failed("unexpected git tree listing"))?;
            let meta = String::from_utf8_lossy(&record[..tab]);
            let fields: Vec<&str> = meta.split_whitespace().collect();
            let [mode, _, oid, size] = fields[..] else {
                return Err(failed("unexpected git tree listing"));
            };
            let raw = &record[tab + 1..];
            entries.push(TreeEntry {
                mode: mode.to_owned(),
                oid: oid.to_owned(),
                size: size.parse().ok(),
                path: std::str::from_utf8(raw)
                    .map(str::to_owned)
                    .map_err(|_| String::from_utf8_lossy(raw).into_owned()),
            });
        }
        Ok(entries)
    }

    /// Untracked files outside the repository's ignore rules; a nested
    /// repository is listed as its directory with a trailing `/`.
    pub fn untracked(&self) -> Result<Vec<Result<String, String>>, CommandError> {
        let out = self
            .run(&["ls-files", "-z", "--others", "--exclude-standard"])?
            .ok_or_else(|| failed("git could not list untracked files"))?;
        Ok(out
            .split(|b| *b == 0)
            .filter(|r| !r.is_empty())
            .map(|raw| {
                std::str::from_utf8(raw)
                    .map(str::to_owned)
                    .map_err(|_| String::from_utf8_lossy(raw).into_owned())
            })
            .collect())
    }

    /// Blob contents by object id, each at most `max` bytes.
    pub fn blobs(&self, oids: &[String], max: u64) -> Result<Vec<Vec<u8>>, CommandError> {
        if oids.is_empty() {
            return Ok(Vec::new());
        }
        let mut command = self.command(&["cat-file", "--batch"]);
        let mut child = command
            .stdin(Stdio::piped())
            .spawn()
            .map_err(|_| failed("git is not available to read the repository"))?;
        let mut stdin = child.stdin.take().expect("piped stdin");
        let input: String = oids.iter().map(|oid| format!("{oid}\n")).collect();
        let writer = std::thread::spawn(move || {
            let _ = stdin.write_all(input.as_bytes());
        });
        let stdout = child.stdout.take().expect("piped stdout");
        let count = oids.len();
        let reader = std::thread::spawn(move || -> Option<Vec<Vec<u8>>> {
            let mut reader = BufReader::new(stdout);
            let mut blobs = Vec::with_capacity(count);
            for _ in 0..count {
                let mut header = String::new();
                reader.read_line(&mut header).ok()?;
                let size: u64 = match header.split_whitespace().collect::<Vec<_>>()[..] {
                    [_, "blob", size] => size.parse().ok()?,
                    _ => return None,
                };
                if size > max {
                    return None;
                }
                let mut blob = vec![0; size as usize + 1];
                reader.read_exact(&mut blob).ok()?;
                blob.pop();
                blobs.push(blob);
            }
            Some(blobs)
        });
        let _ = writer.join();
        let deadline = Instant::now() + TIMEOUT;
        while !reader.is_finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        if !reader.is_finished() {
            let _ = child.kill();
        }
        let _ = child.wait();
        reader
            .join()
            .ok()
            .flatten()
            .ok_or_else(|| failed("git could not read committed file contents"))
    }
}
