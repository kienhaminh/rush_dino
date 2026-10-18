//! Modes the Supervisor runs in its own children: the output drainer, the
//! policy probe and the trampoline that enters a domain before exec.
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::fd::FromRawFd,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    thread,
};

use rushdino_supervisor::channel::CHANNEL_FD;

const READ_CHUNK: usize = 64 * 1024;

/// `drain DIR MAX [keep]`: copies a domain's stdout (fd 3) and stderr (fd 4)
/// into `DIR/stdout` and `DIR/stderr` up to MAX bytes in total. The stream
/// that crosses the bound is closed, or with `keep` read and discarded, and
/// `DIR/truncated` marks it; `DIR/drained` marks that both streams reached
/// end of file. It holds no authority and outlives a Supervisor that dies.
pub fn drain(args: &[String]) -> i32 {
    let (Some(dir), Some(max)) = (
        args.first(),
        args.get(1).and_then(|m| m.parse::<u64>().ok()),
    ) else {
        return 2;
    };
    let keep = args.get(2).is_some_and(|mode| mode == "keep");
    // SAFETY: ignoring SIGPIPE/SIGHUP keeps the copy running without a terminal.
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_IGN);
        libc::signal(libc::SIGHUP, libc::SIG_IGN);
    }
    let dir = PathBuf::from(dir);
    let total = Arc::new(AtomicU64::new(0));
    let copies: Vec<_> = [(3, "stdout"), (4, "stderr")]
        .into_iter()
        .map(|(fd, name)| {
            let (dir, total) = (dir.clone(), total.clone());
            thread::spawn(move || {
                // SAFETY: the Supervisor handed this descriptor to the drainer alone.
                let pipe = unsafe { File::from_raw_fd(fd) };
                let file = OpenOptions::new().append(true).open(dir.join(name));
                if let Ok(file) = file {
                    copy_bounded(pipe, file, &total, max, &dir, keep);
                }
            })
        })
        .collect();
    for copy in copies {
        let _ = copy.join();
    }
    let _ = File::create(dir.join("drained")).and_then(|f| f.sync_all());
    0
}

fn copy_bounded(
    mut pipe: File,
    mut file: File,
    total: &AtomicU64,
    max: u64,
    dir: &Path,
    keep: bool,
) {
    let mut buffer = vec![0u8; READ_CHUNK];
    loop {
        let n = match pipe.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(n) => n as u64,
        };
        let before = total.fetch_add(n, Ordering::SeqCst);
        let room = max.saturating_sub(before).min(n);
        if room > 0 {
            let _ = file.write_all(&buffer[..usize::try_from(room).expect("chunk")]);
        }
        if room < n {
            if !dir.join("truncated").exists() {
                let _ = File::create(dir.join("truncated"));
            }
            if !keep {
                break;
            }
        }
    }
    let _ = file.sync_all();
}

/// `check-policy FILE`: exit 0 when the policy compiles and applies.
pub fn check_policy(path: &Path) -> i32 {
    match fs::read_to_string(path)
        .map_err(|e| e.to_string())
        .and_then(|p| crate::label::apply(&p))
    {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("{error}");
            1
        }
    }
}

/// Leaves the caller's session, keeps only stdio, the status descriptor
/// and the task channel, which moves to fd 3, then enters the policy and
/// the working directory. Returns the status descriptor; a failure is
/// reported on it as `[stage, errno]` and returned as the exit code.
pub fn enter(policy: &str, cwd: &str, status_fd: i32, channel: Option<i32>) -> Result<i32, i32> {
    let mut status_fd = status_fd;
    // SAFETY: single-threaded process before exec; plain descriptor calls.
    unsafe {
        libc::setsid();
        if let Some(channel) = channel {
            if status_fd == CHANNEL_FD {
                status_fd = libc::fcntl(status_fd, libc::F_DUPFD, CHANNEL_FD + 1);
            }
            if channel != CHANNEL_FD {
                libc::dup2(channel, CHANNEL_FD);
            }
            libc::fcntl(CHANNEL_FD, libc::F_SETFD, 0);
        }
        libc::fcntl(status_fd, libc::F_SETFD, libc::FD_CLOEXEC);
        for fd in 3..4096 {
            if fd != status_fd && !(channel.is_some() && fd == CHANNEL_FD) {
                libc::close(fd);
            }
        }
    }
    let profile = match fs::read_to_string(policy) {
        Ok(profile) => profile,
        Err(error) => return Err(report(status_fd, 1, error.raw_os_error().unwrap_or(0))),
    };
    if crate::label::apply(&profile).is_err() {
        return Err(report(status_fd, 1, libc::EPERM));
    }
    if let Err(error) = std::env::set_current_dir(cwd) {
        return Err(report(status_fd, 2, error.raw_os_error().unwrap_or(0)));
    }
    Ok(status_fd)
}

fn report(status_fd: i32, stage: u32, errno: i32) -> i32 {
    let mut bytes = stage.to_le_bytes().to_vec();
    bytes.extend_from_slice(&errno.to_le_bytes());
    // SAFETY: writes a local buffer to the owned status descriptor.
    unsafe { libc::write(status_fd, bytes.as_ptr().cast(), bytes.len()) };
    127
}

/// `exec POLICY CWD STATUS_FD CHANNEL -- ARGV...`: the trampoline. CHANNEL
/// is `-` or the inherited task channel. It enters the domain, then execs;
/// a failed exec is reported like a failed entry.
pub fn trampoline(args: &[String]) -> i32 {
    let (Some(policy), Some(cwd), Some(fd), Some(channel), Some(separator)) = (
        args.first(),
        args.get(1),
        args.get(2),
        args.get(3),
        args.get(4),
    ) else {
        return 2;
    };
    let (Ok(status_fd), Ok(channel)) = (
        fd.parse::<i32>(),
        match channel.as_str() {
            "-" => Ok(None),
            fd => fd.parse::<i32>().map(Some),
        },
    ) else {
        return 2;
    };
    let argv = &args[5..];
    if separator != "--" || argv.is_empty() {
        return 2;
    }
    let status_fd = match enter(policy, cwd, status_fd, channel) {
        Ok(fd) => fd,
        Err(code) => return code,
    };
    use std::os::unix::process::CommandExt;
    let error = Command::new(&argv[0]).args(&argv[1..]).exec();
    report(status_fd, 3, error.raw_os_error().unwrap_or(0))
}
