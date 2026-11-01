//! The test backend's domain membership (ADR 0062): no sandbox. A process
//! is a member when its environment carries the domain's [`MARKER`], which
//! the trampoline and everything it starts inherit; a process that clears
//! its environment escapes. Stop mirrors the Seatbelt backend: SIGTERM for a
//! grace period, then freeze and kill by pid and start time, confirmed only
//! after repeated clean passes. Linux only, for integration tests.
use std::{
    collections::HashSet,
    fs,
    time::{Duration, Instant},
};

use serde_json::{json, Value};

/// The environment variable naming a process's domain.
pub const MARKER: &str = "RUSHDINO_TEST_DOMAIN";
const MAX_PASSES: usize = 512;

pub struct Label {
    marker: Vec<u8>,
}

/// A member's pid and its start time, which tells a reused pid apart.
type Generation = (i32, u64);

/// A process's state letter and start time, from `/proc/PID/stat`.
fn stat(pid: i32) -> Option<(char, u64)> {
    let text = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let rest = &text[text.rfind(')')? + 1..];
    let fields: Vec<&str> = rest.split_whitespace().collect();
    let state = fields.first()?.chars().next()?;
    let start = fields.get(19)?.parse().ok()?;
    Some((state, start))
}

fn alive(generation: Generation) -> bool {
    stat(generation.0).is_some_and(|(state, start)| start == generation.1 && !dead(state))
}

fn dead(state: char) -> bool {
    matches!(state, 'Z' | 'X' | 'x')
}

impl Label {
    pub fn new(domain: &str) -> Self {
        Self {
            marker: format!("{MARKER}={domain}").into_bytes(),
        }
    }

    pub fn since(domain: &str, _prepared_secs: u64) -> Self {
        Self::new(domain)
    }

    /// Kept for the policy text the receipt hashes; nothing enforces it.
    pub fn name(domain: &str) -> String {
        format!("org.rushdino.domain.{domain}")
    }

    /// Live members, with whether each is stopped; `None` when `/proc`
    /// cannot be listed.
    fn scan(&self) -> Option<Vec<(Generation, bool)>> {
        let own = std::process::id() as i32;
        let mut members = Vec::new();
        for entry in fs::read_dir("/proc").ok()?.flatten() {
            let Some(pid) = entry
                .file_name()
                .to_str()
                .and_then(|n| n.parse::<i32>().ok())
            else {
                continue;
            };
            if pid <= 1 || pid == own {
                continue;
            }
            let Ok(environ) = fs::read(format!("/proc/{pid}/environ")) else {
                continue;
            };
            if !environ.split(|b| *b == 0).any(|var| var == self.marker) {
                continue;
            }
            let Some((state, start)) = stat(pid) else {
                continue;
            };
            if !dead(state) {
                members.push(((pid, start), matches!(state, 'T' | 't')));
            }
        }
        Some(members)
    }

    fn signal(generation: Generation, signal: libc::c_int) -> bool {
        // SAFETY: kill only sends a signal; the start time was checked just before.
        alive(generation) && unsafe { libc::kill(generation.0, signal) } == 0
    }

    pub fn members(&self) -> Option<usize> {
        self.scan().map(|members| members.len())
    }

    /// Sends SIGTERM once to every member, including members forked during
    /// the grace, until none is left or `grace` passes.
    pub fn terminate(&self, grace: Duration) -> Value {
        let started = Instant::now();
        let mut signalled: Vec<Generation> = Vec::new();
        let mut left = None;
        let mut rounds = 0;
        while started.elapsed() < grace && rounds < MAX_PASSES {
            rounds += 1;
            let Some(members) = self.scan() else {
                left = None;
                std::thread::sleep(Duration::from_millis(50));
                continue;
            };
            left = Some(members.len());
            if members.is_empty() {
                break;
            }
            for (generation, _) in members {
                if !signalled.contains(&generation) && Self::signal(generation, libc::SIGTERM) {
                    signalled.push(generation);
                }
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        json!({
            "termSignals": signalled.len(),
            "graceMs": started.elapsed().as_millis() as u64,
            "membersAfterGrace": left,
        })
    }

    /// Freezes then kills every member; `confirmed` only after three clean
    /// passes within `bound`.
    pub fn stop(&self, bound: Duration) -> (bool, Value) {
        let started = Instant::now();
        let deadline = started + bound;
        let freeze_until = deadline - bound.mul_f64(0.25).min(Duration::from_secs(1));
        let mut seen: HashSet<Generation> = HashSet::new();
        let (mut rounds, mut killed, mut errors, mut quiet) = (0, 0, 0, 0);
        while Instant::now() < freeze_until && rounds < MAX_PASSES {
            rounds += 1;
            let Some(members) = self.scan() else {
                errors += 1;
                quiet = 0;
                continue;
            };
            let mut all_stopped = true;
            for (generation, stopped) in members {
                seen.insert(generation);
                if !stopped {
                    all_stopped = false;
                    Self::signal(generation, libc::SIGSTOP);
                }
            }
            quiet = if all_stopped { quiet + 1 } else { 0 };
            if quiet >= 2 {
                break;
            }
        }
        quiet = 0;
        let mut left = (0, 0);
        let mut kill_rounds = 0;
        while Instant::now() < deadline && kill_rounds < MAX_PASSES {
            kill_rounds += 1;
            let Some(members) = self.scan() else {
                errors += 1;
                quiet = 0;
                continue;
            };
            for (generation, _) in &members {
                seen.insert(*generation);
                if Self::signal(*generation, libc::SIGKILL) {
                    killed += 1;
                }
            }
            let seen_alive = seen.iter().filter(|g| alive(**g)).count();
            left = (members.len(), seen_alive);
            quiet = if left == (0, 0) { quiet + 1 } else { 0 };
            if quiet >= 3 {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let confirmed = quiet >= 3 && Instant::now() <= deadline;
        let summary = json!({
            "stop": if confirmed { "confirmed_stopped" } else { "unconfirmed" },
            "elapsedMs": started.elapsed().as_millis() as u64,
            "stopRounds": rounds,
            "killSignals": killed,
            "seen": seen.len(),
            "membersLeft": left.0,
            "seenAlive": left.1,
            "uncertain": errors,
        });
        (confirmed, summary)
    }
}

/// The test backend applies no policy.
pub fn apply(_profile: &str) -> Result<(), String> {
    Ok(())
}
