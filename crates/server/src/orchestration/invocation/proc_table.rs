//! Read-only view of the host process table. It proves a recorded child is still the
//! same process (PID plus OS start time) before any signal after restart, and finds
//! descendants that left the child's process group before the group is stopped.

/// One process as observed now. `start` is an opaque, host-stable start-time marker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::orchestration) struct ProcInfo {
    pub pid: u32,
    pub ppid: u32,
    pub pgid: u32,
    pub start: String,
    pub zombie: bool,
}

/// Start marker of a live process, captured while the caller still owns it unreaped.
pub(in crate::orchestration) fn start_marker(pid: u32) -> Option<String> {
    info(pid).map(|process| process.start)
}

/// Every live descendant of `root` reachable through parent links right now.
pub(super) fn descendants(root: u32) -> Vec<ProcInfo> {
    let table: Vec<ProcInfo> = all_pids().into_iter().filter_map(info).collect();
    let mut found: Vec<ProcInfo> = Vec::new();
    let mut frontier = vec![root];
    while let Some(parent) = frontier.pop() {
        for process in table.iter().filter(|p| p.ppid == parent && p.pid != root) {
            if !found.iter().any(|seen| seen.pid == process.pid) {
                frontier.push(process.pid);
                found.push(process.clone());
            }
        }
    }
    found
}

/// Whether the exact observed process (same PID and start) is still running.
pub(super) fn still_running(process: &ProcInfo) -> bool {
    info(process.pid).is_some_and(|now| now.start == process.start && !now.zombie)
}

#[cfg(target_os = "linux")]
pub(in crate::orchestration) fn info(pid: u32) -> Option<ProcInfo> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The command name may contain spaces or parentheses; fields resume after the last ')'.
    let fields: Vec<&str> = stat
        .get(stat.rfind(')')? + 1..)?
        .split_whitespace()
        .collect();
    let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").ok()?;
    Some(ProcInfo {
        pid,
        ppid: fields.get(1)?.parse().ok()?,
        pgid: fields.get(2)?.parse().ok()?,
        start: format!("{}:{}", boot.trim(), fields.get(19)?),
        zombie: *fields.first()? == "Z",
    })
}

#[cfg(target_os = "linux")]
fn all_pids() -> Vec<u32> {
    std::fs::read_dir("/proc")
        .map(|entries| {
            entries
                .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse().ok())
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(target_os = "macos")]
pub(in crate::orchestration) fn info(pid: u32) -> Option<ProcInfo> {
    const SZOMB: u32 = 5;
    let raw_pid = libc::c_int::try_from(pid).ok()?;
    // SAFETY: proc_bsdinfo is plain old data and the size passed matches the buffer.
    let mut bsd: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    // SAFETY: the kernel writes at most `size` bytes into `bsd`.
    let written = unsafe {
        libc::proc_pidinfo(
            raw_pid,
            libc::PROC_PIDTBSDINFO,
            0,
            (&mut bsd as *mut libc::proc_bsdinfo).cast(),
            size,
        )
    };
    (written == size).then(|| ProcInfo {
        pid,
        ppid: bsd.pbi_ppid,
        pgid: bsd.pbi_pgid,
        start: format!("{}.{:06}", bsd.pbi_start_tvsec, bsd.pbi_start_tvusec),
        zombie: bsd.pbi_status == SZOMB,
    })
}

#[cfg(target_os = "macos")]
fn all_pids() -> Vec<u32> {
    // SAFETY: a null buffer asks only for the current number of processes.
    let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
    let Ok(count) = usize::try_from(count) else {
        return Vec::new();
    };
    let mut pids = vec![0 as libc::pid_t; count + 64];
    let bytes = (pids.len() * std::mem::size_of::<libc::pid_t>()) as libc::c_int;
    // SAFETY: the buffer holds `bytes` bytes; the call returns the number of PIDs written.
    let written = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes) };
    let written = usize::try_from(written).unwrap_or(0).min(pids.len());
    pids[..written]
        .iter()
        .filter_map(|pid| u32::try_from(*pid).ok())
        .filter(|pid| *pid > 0)
        .collect()
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(in crate::orchestration) fn info(_pid: u32) -> Option<ProcInfo> {
    // Without a supported process table, ownership can never be proven.
    None
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn all_pids() -> Vec<u32> {
    Vec::new()
}
