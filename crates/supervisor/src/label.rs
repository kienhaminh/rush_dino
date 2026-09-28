//! Domain membership by Seatbelt label: a process is a member when its
//! sandbox allows the domain's unique `mach-lookup` label and denies the
//! paired control name. Unsandboxed and foreign-domain processes fail one
//! of the two checks. Stop sends SIGTERM for a grace period, then freezes
//! and kills members by audit token and confirms only after repeated clean
//! passes.
use std::{
    ffi::{c_char, c_int, c_void, CString},
    time::{Duration, Instant},
};

use serde_json::{json, Value};

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct AuditToken {
    val: [u32; 8],
}

impl AuditToken {
    fn pid(self) -> i32 {
        self.val[5] as i32
    }

    fn version(self) -> u32 {
        self.val[7]
    }
}

#[repr(C)]
struct UniqIdInfo {
    uuid: [u8; 16],
    uniqueid: u64,
    reserved: [u64; 4],
}

const SANDBOX_FILTER_GLOBAL_NAME: c_int = 2;
const PROC_PIDUNIQIDENTIFIERINFO: c_int = 17;
const TASK_AUDIT_TOKEN: c_int = 15;
const TASK_AUDIT_TOKEN_COUNT: u32 = 8;
const SZOMB: u32 = 5;
const SSTOP: u32 = 4;
const MAX_SEEN: usize = 8192;
const MAX_PASSES: usize = 512;
const COUNT_PASSES: usize = 5;

extern "C" {
    fn sandbox_check_by_audit_token(
        token: AuditToken,
        operation: *const c_char,
        kind: c_int,
        ...
    ) -> c_int;
    fn sandbox_check(pid: libc::pid_t, operation: *const c_char, kind: c_int, ...) -> c_int;
    fn proc_signal_with_audittoken(token: *mut AuditToken, signal: c_int) -> c_int;
    fn task_name_for_pid(
        target: libc::mach_port_t,
        pid: c_int,
        task: *mut libc::mach_port_t,
    ) -> c_int;
    fn task_info(
        task: libc::mach_port_t,
        flavor: c_int,
        info: *mut c_int,
        count: *mut u32,
    ) -> c_int;
    fn mach_port_deallocate(task: libc::mach_port_t, name: libc::mach_port_t) -> c_int;
    static mach_task_self_: libc::mach_port_t;
}

pub struct Label {
    label: CString,
    control: CString,
    t0: u64,
}

enum Class {
    Gone,
    Foreign,
    Member { token: AuditToken, stopped: bool },
    Uncertain,
}

#[derive(Default)]
struct Pass {
    members: usize,
    stopped: usize,
    acted: usize,
    uncertain: usize,
    signal_errors: usize,
    enumeration_error: bool,
}

fn gone(pid: i32) -> bool {
    if zombie(pid) {
        return true;
    }
    // SAFETY: signal 0 only checks existence.
    unsafe { libc::kill(pid, 0) < 0 && *libc::__error() == libc::ESRCH }
}

fn zombie(pid: i32) -> bool {
    bsdinfo(pid).is_some_and(|info| info.status == SZOMB)
}

struct Info {
    status: u32,
    start_sec: u64,
    uid: u32,
    ruid: u32,
}

/// `proc_pidinfo`, falling back to `sysctl KERN_PROC_PID`, which still
/// answers for zombies.
fn bsdinfo(pid: i32) -> Option<Info> {
    // SAFETY: the buffer is a correctly sized, zeroed proc_bsdinfo.
    let info = unsafe {
        let mut info: libc::proc_bsdinfo = std::mem::zeroed();
        let size = std::mem::size_of::<libc::proc_bsdinfo>() as c_int;
        let got = libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&raw mut info).cast(), size);
        (got == size && info.pbi_pid == pid as u32).then_some(info)
    };
    if let Some(info) = info {
        return Some(Info {
            status: info.pbi_status,
            start_sec: info.pbi_start_tvsec,
            uid: info.pbi_uid,
            ruid: info.pbi_ruid,
        });
    }
    kinfo(pid)
}

/// Offsets into the arm64 `struct kinfo_proc` (648 bytes), which libc does
/// not declare for Apple targets.
fn kinfo(pid: i32) -> Option<Info> {
    const SIZE: usize = 648;
    let mut buffer = [0u8; SIZE];
    let mut len = SIZE;
    let mut mib = [libc::CTL_KERN, libc::KERN_PROC, libc::KERN_PROC_PID, pid];
    // SAFETY: the buffer and length describe a writable kinfo_proc.
    let rc = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            4,
            buffer.as_mut_ptr().cast(),
            &raw mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    let field = |at: usize| u32::from_ne_bytes(buffer[at..at + 4].try_into().expect("4 bytes"));
    if rc != 0 || len != SIZE || field(40) as i32 != pid {
        return None;
    }
    Some(Info {
        status: u32::from(buffer[36]),
        start_sec: u64::from_ne_bytes(buffer[0..8].try_into().expect("8 bytes")),
        uid: field(420),
        ruid: field(392),
    })
}

/// `Some(token)`, `None` when unreadable, `Err(())` when the process is gone.
fn audit_token(pid: i32) -> Result<Option<AuditToken>, ()> {
    // SAFETY: out-parameters are valid for the declared sizes.
    unsafe {
        let mut task: libc::mach_port_t = 0;
        if task_name_for_pid(mach_task_self_, pid, &raw mut task) != 0 || task == 0 {
            return if gone(pid) { Err(()) } else { Ok(None) };
        }
        let mut token = AuditToken::default();
        let mut count = TASK_AUDIT_TOKEN_COUNT;
        let rc = task_info(
            task,
            TASK_AUDIT_TOKEN,
            (&raw mut token).cast(),
            &raw mut count,
        );
        mach_port_deallocate(mach_task_self_, task);
        if rc != 0 || count < TASK_AUDIT_TOKEN_COUNT {
            return if gone(pid) { Err(()) } else { Ok(None) };
        }
        Ok((token.pid() == pid).then_some(token))
    }
}

fn uniqueid(pid: i32) -> Option<u64> {
    // SAFETY: the buffer matches the flavor-17 layout.
    unsafe {
        let mut info: UniqIdInfo = std::mem::zeroed();
        let size = std::mem::size_of::<UniqIdInfo>() as c_int;
        let got = libc::proc_pidinfo(
            pid,
            PROC_PIDUNIQIDENTIFIERINFO,
            0,
            (&raw mut info).cast::<c_void>(),
            size,
        );
        (got == size).then_some(info.uniqueid)
    }
}

fn list_pids() -> Option<Vec<i32>> {
    // SAFETY: the buffer holds `capacity` pids.
    unsafe {
        let estimate = libc::proc_listallpids(std::ptr::null_mut(), 0);
        if estimate <= 0 {
            return None;
        }
        let mut capacity = estimate as usize + 64;
        for _ in 0..6 {
            let mut pids = vec![0i32; capacity];
            let bytes = (capacity * std::mem::size_of::<i32>()) as c_int;
            let found = libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes);
            if found <= 0 {
                return None;
            }
            if (found as usize) < capacity {
                pids.truncate(found as usize);
                return Some(pids);
            }
            capacity *= 2;
        }
        None
    }
}

fn wall_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

impl Label {
    pub fn new(domain: &str) -> Self {
        Self::since(domain, wall_secs())
    }

    /// A domain prepared at `prepared_secs`; processes started since then
    /// that cannot be classified keep its membership uncertain.
    pub fn since(domain: &str, prepared_secs: u64) -> Self {
        Self {
            label: CString::new(Self::name(domain)).expect("hex domain"),
            control: CString::new(format!("org.rushdino.control.{domain}")).expect("hex domain"),
            t0: prepared_secs.saturating_sub(1),
        }
    }

    /// The `mach-lookup` global name a domain's policy allows.
    pub fn name(domain: &str) -> String {
        format!("org.rushdino.domain.{domain}")
    }

    fn check_token(&self, token: AuditToken, name: &CString) -> c_int {
        let op = c"mach-lookup";
        // SAFETY: valid C strings; the SPI takes the name as its variadic argument.
        unsafe {
            sandbox_check_by_audit_token(
                token,
                op.as_ptr(),
                SANDBOX_FILTER_GLOBAL_NAME,
                name.as_ptr(),
            )
        }
    }

    fn check_pid(&self, pid: i32, name: &CString) -> c_int {
        let op = c"mach-lookup";
        // SAFETY: as above, by pid.
        unsafe { sandbox_check(pid, op.as_ptr(), SANDBOX_FILTER_GLOBAL_NAME, name.as_ptr()) }
    }

    fn by_pid(&self, pid: i32) -> Class {
        let Some(before) = uniqueid(pid) else {
            return if gone(pid) {
                Class::Gone
            } else {
                Class::Uncertain
            };
        };
        let label = self.check_pid(pid, &self.label);
        let control = self.check_pid(pid, &self.control);
        if uniqueid(pid) != Some(before) {
            return if gone(pid) {
                Class::Gone
            } else {
                Class::Uncertain
            };
        }
        let valid = (0..=1).contains(&label) && (0..=1).contains(&control);
        if !valid || (label, control) == (0, 1) {
            Class::Uncertain
        } else {
            Class::Foreign
        }
    }

    fn classify(&self, pid: i32) -> (Class, bool) {
        let Some(info) = bsdinfo(pid) else {
            if zombie(pid) || gone(pid) {
                return (Class::Gone, false);
            }
            return (self.by_pid(pid), true);
        };
        let in_scope = info.start_sec == 0 || info.start_sec >= self.t0;
        if info.status == SZOMB {
            return (Class::Gone, in_scope);
        }
        // SAFETY: getuid cannot fail.
        let uid = unsafe { libc::getuid() };
        if info.uid != uid && info.ruid != uid {
            return (Class::Foreign, in_scope);
        }
        let token = match audit_token(pid) {
            Err(()) => return (Class::Gone, in_scope),
            Ok(None) => return (self.by_pid(pid), in_scope),
            Ok(Some(token)) => token,
        };
        let label = self.check_token(token, &self.label);
        let control = self.check_token(token, &self.control);
        let class = match (label, control) {
            (0, 1) => Class::Member {
                token,
                stopped: info.status == SSTOP,
            },
            (0 | 1, 0 | 1) => Class::Foreign,
            _ => Class::Uncertain,
        };
        (class, in_scope)
    }

    fn pass(&self, signal: c_int, seen: &mut Vec<AuditToken>) -> Pass {
        let mut result = Pass::default();
        let Some(pids) = list_pids() else {
            result.enumeration_error = true;
            return result;
        };
        // SAFETY: getpid cannot fail.
        let own = unsafe { libc::getpid() };
        for pid in pids {
            if pid <= 1 || pid == own {
                continue;
            }
            match self.classify(pid) {
                (Class::Uncertain, true) => result.uncertain += 1,
                (Class::Member { mut token, stopped }, _) => {
                    result.members += 1;
                    let fresh = !seen.contains(&token);
                    if fresh && seen.len() < MAX_SEEN {
                        seen.push(token);
                    }
                    if signal == libc::SIGTERM && !fresh {
                        continue;
                    }
                    if signal == libc::SIGSTOP && stopped {
                        result.stopped += 1;
                        continue;
                    }
                    if signal == 0 {
                        continue;
                    }
                    // SAFETY: the token was read for this live process generation.
                    let rc = unsafe { proc_signal_with_audittoken(&raw mut token, signal) };
                    if rc == 0 {
                        result.acted += 1;
                        if signal == libc::SIGSTOP {
                            result.stopped += 1;
                        }
                    } else if rc == libc::ESRCH {
                        result.members -= 1;
                    } else {
                        result.signal_errors += 1;
                    }
                }
                _ => {}
            }
        }
        result
    }

    /// Remembered members still alive in the same generation, and how many
    /// could not be identified.
    fn seen_alive(seen: &[AuditToken]) -> (usize, usize) {
        let (mut alive, mut uncertain) = (0, 0);
        for token in seen {
            if zombie(token.pid()) {
                continue;
            }
            match audit_token(token.pid()) {
                Err(()) => {}
                Ok(None) if gone(token.pid()) => {}
                Ok(None) => uncertain += 1,
                Ok(Some(current)) if current.version() == token.version() => alive += 1,
                Ok(Some(_)) => {}
            }
        }
        (alive, uncertain)
    }

    /// Current members from the first of a few passes that identifies every
    /// process it sees, or `None` when none does.
    pub fn members(&self) -> Option<usize> {
        for attempt in 0..COUNT_PASSES {
            if attempt > 0 {
                std::thread::sleep(Duration::from_millis(20));
            }
            let pass = self.pass(0, &mut Vec::new());
            if !pass.enumeration_error && pass.uncertain == 0 {
                return Some(pass.members);
            }
        }
        None
    }

    /// Sends SIGTERM once to every member, including members forked during
    /// the grace, until none is left or `grace` passes.
    pub fn terminate(&self, grace: Duration) -> Value {
        let started = Instant::now();
        let mut signalled = Vec::new();
        let mut left = None;
        let mut rounds = 0;
        while started.elapsed() < grace && rounds < MAX_PASSES {
            let pass = self.pass(libc::SIGTERM, &mut signalled);
            rounds += 1;
            let clean = !pass.enumeration_error && pass.uncertain == 0;
            left = clean.then_some(pass.members);
            if left == Some(0) {
                break;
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
        let mut seen = Vec::new();
        let (mut rounds, mut killed, mut errors, mut quiet) = (0, 0, 0, 0);
        while Instant::now() < freeze_until && rounds < MAX_PASSES {
            let pass = self.pass(libc::SIGSTOP, &mut seen);
            rounds += 1;
            errors += usize::from(pass.enumeration_error) + pass.signal_errors;
            if pass.enumeration_error || pass.uncertain > 0 || pass.signal_errors > 0 {
                quiet = 0;
            } else if pass.members == pass.stopped {
                quiet += 1;
                if quiet >= 2 {
                    break;
                }
            } else {
                quiet = 0;
            }
        }
        quiet = 0;
        let mut kill_rounds = 0;
        let mut left = (0, 0, 0);
        while Instant::now() < deadline && kill_rounds < MAX_PASSES {
            let pass = self.pass(libc::SIGKILL, &mut seen);
            killed += pass.acted;
            errors += usize::from(pass.enumeration_error) + pass.signal_errors;
            let (alive, unidentified) = Self::seen_alive(&seen);
            left = (pass.members, alive, pass.uncertain + unidentified);
            if !pass.enumeration_error && pass.signal_errors == 0 && left == (0, 0, 0) {
                quiet += 1;
                if quiet >= 3 {
                    break;
                }
            } else {
                quiet = 0;
            }
            kill_rounds += 1;
            std::thread::sleep(Duration::from_millis(20));
        }
        let confirmed =
            quiet >= 3 && errors == 0 && seen.len() < MAX_SEEN && Instant::now() <= deadline;
        let summary = json!({
            "stop": if confirmed { "confirmed_stopped" } else { "unconfirmed" },
            "elapsedMs": started.elapsed().as_millis() as u64,
            "stopRounds": rounds,
            "killSignals": killed,
            "seen": seen.len(),
            "membersLeft": left.0,
            "seenAlive": left.1,
            "uncertain": left.2,
        });
        (confirmed, summary)
    }
}

/// Applies `profile` to the calling process; later execs inherit it.
pub fn apply(profile: &str) -> Result<(), String> {
    extern "C" {
        fn sandbox_init(profile: *const c_char, flags: u64, error: *mut *mut c_char) -> c_int;
        fn sandbox_free_error(error: *mut c_char);
    }
    let text = CString::new(profile).map_err(|_| "profile contains NUL".to_owned())?;
    let mut error: *mut c_char = std::ptr::null_mut();
    // SAFETY: valid C string; the error string is freed by its owner API.
    unsafe {
        if sandbox_init(text.as_ptr(), 0, &raw mut error) == 0 {
            return Ok(());
        }
        let message = if error.is_null() {
            "sandbox_init failed".to_owned()
        } else {
            let message = std::ffi::CStr::from_ptr(error)
                .to_string_lossy()
                .into_owned();
            sandbox_free_error(error);
            message
        };
        Err(message)
    }
}
