//! Host figures for `machine.status`: load, memory, disk and top processes.
//! Every probe degrades to `null` or an empty list instead of failing.
use std::path::Path;
#[cfg(unix)]
use std::process::Command;

use serde_json::{json, Value};

const TOP_PROCESSES: usize = 10;

pub(super) fn host() -> Value {
    json!({
        "os": std::env::consts::OS,
        "cores": std::thread::available_parallelism().map_or(1, |n| n.get()),
        "loadAverage": load_average(),
        "uptimeSecs": uptime_secs(),
    })
}

#[cfg(unix)]
fn load_average() -> Option<[f64; 3]> {
    let mut load = [0.0f64; 3];
    // SAFETY: `load` has room for the three samples requested.
    let filled = unsafe { libc::getloadavg(load.as_mut_ptr(), 3) };
    (filled == 3).then_some(load)
}

#[cfg(windows)]
fn load_average() -> Option<[f64; 3]> {
    None
}

pub(super) fn disk(path: &Path) -> Value {
    disk_bytes(path).map_or(Value::Null, |(total, available)| {
        json!({
            "path": path.display().to_string(),
            "totalBytes": total,
            "availableBytes": available.min(total),
        })
    })
}

pub(super) fn memory() -> Value {
    memory_bytes().map_or(
        Value::Null,
        |(total, used)| json!({"totalBytes": total, "usedBytes": used.min(total)}),
    )
}

pub(super) fn processes() -> Value {
    let mut rows = list_processes();
    rows.sort_by(|a, b| b.cpu.total_cmp(&a.cpu));
    let top_cpu: Vec<Value> = rows.iter().take(TOP_PROCESSES).map(Process::json).collect();
    rows.sort_by_key(|b| std::cmp::Reverse(b.memory));
    let top_memory: Vec<Value> = rows.iter().take(TOP_PROCESSES).map(Process::json).collect();
    json!({"topCpu": top_cpu, "topMemory": top_memory})
}

struct Process {
    pid: u64,
    name: String,
    cpu: f64,
    memory: u64,
}

impl Process {
    fn json(&self) -> Value {
        json!({
            "pid": self.pid,
            "name": self.name,
            "cpuPercent": (self.cpu * 10.0).round() / 10.0,
            "memoryBytes": self.memory,
        })
    }
}

#[cfg(unix)]
fn list_processes() -> Vec<Process> {
    let Some(out) = run("ps", &["-A", "-o", "pid=,pcpu=,rss=,comm="]) else {
        return Vec::new();
    };
    out.lines().filter_map(parse_process).collect()
}

#[cfg(unix)]
fn parse_process(line: &str) -> Option<Process> {
    let mut fields = line.split_whitespace();
    let pid = fields.next()?.parse().ok()?;
    let cpu = fields.next()?.replace(',', ".").parse().ok()?;
    let rss_kib: u64 = fields.next()?.parse().ok()?;
    let command = fields.collect::<Vec<_>>().join(" ");
    let name = command.rsplit('/').next().unwrap_or_default().trim();
    (!name.is_empty()).then(|| Process {
        pid,
        name: name.to_owned(),
        cpu,
        memory: rss_kib * 1024,
    })
}

#[cfg(unix)]
fn run(program: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(program).args(args).output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(windows)]
fn list_processes() -> Vec<Process> {
    let mut system = sysinfo::System::new();
    system.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
    std::thread::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL);
    system.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
    system
        .processes()
        .iter()
        .map(|(pid, process)| Process {
            pid: u64::from(pid.as_u32()),
            name: process.name().to_string_lossy().into_owned(),
            cpu: f64::from(process.cpu_usage()),
            memory: process.memory(),
        })
        .collect()
}

#[cfg(windows)]
pub(super) fn disk_bytes(path: &Path) -> Option<(u64, u64)> {
    let path = path
        .to_string_lossy()
        .replace('/', "\\")
        .to_ascii_lowercase();
    let path = path.strip_prefix(r"\\?\").unwrap_or(&path);
    let disks = sysinfo::Disks::new_with_refreshed_list();
    disks
        .list()
        .iter()
        .filter_map(|disk| {
            let mount = disk
                .mount_point()
                .to_string_lossy()
                .replace('/', "\\")
                .to_ascii_lowercase();
            let mount = mount.strip_prefix(r"\\?\").unwrap_or(&mount);
            let prefix = mount.trim_end_matches('\\');
            (path == prefix
                || path
                    .strip_prefix(prefix)
                    .is_some_and(|rest| rest.starts_with('\\')))
            .then_some((prefix.len(), disk.total_space(), disk.available_space()))
        })
        .max_by_key(|entry| entry.0)
        .map(|(_, total, available)| (total, available))
}

#[cfg(target_os = "macos")]
pub(super) fn disk_bytes(path: &Path) -> Option<(u64, u64)> {
    let path = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).ok()?;
    // SAFETY: statfs fills the zeroed struct for a NUL-terminated path.
    let mut stat: libc::statfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statfs(path.as_ptr(), &mut stat) } != 0 {
        return None;
    }
    let block = u64::from(stat.f_bsize);
    Some((stat.f_blocks * block, stat.f_bavail * block))
}

#[cfg(all(unix, not(target_os = "macos")))]
#[allow(clippy::unnecessary_cast)]
pub(super) fn disk_bytes(path: &Path) -> Option<(u64, u64)> {
    let path = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).ok()?;
    // SAFETY: statvfs fills the zeroed struct for a NUL-terminated path.
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(path.as_ptr(), &mut stat) } != 0 {
        return None;
    }
    let block = stat.f_frsize as u64;
    Some((stat.f_blocks as u64 * block, stat.f_bavail as u64 * block))
}

#[cfg(target_os = "macos")]
fn sysctl<T: Copy>(name: &str) -> Option<T> {
    let name = std::ffi::CString::new(name).ok()?;
    let mut value = std::mem::MaybeUninit::<T>::uninit();
    let mut size = std::mem::size_of::<T>();
    // SAFETY: the kernel writes at most `size` bytes into `value`.
    let status = unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            value.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    (status == 0 && size == std::mem::size_of::<T>()).then(|| unsafe { value.assume_init() })
}

#[cfg(target_os = "macos")]
fn memory_bytes() -> Option<(u64, u64)> {
    let total: u64 = sysctl("hw.memsize")?;
    let out = run("vm_stat", &[])?;
    let page: u64 = out
        .lines()
        .next()?
        .split("page size of ")
        .nth(1)?
        .split_whitespace()
        .next()?
        .parse()
        .ok()?;
    let pages = |label: &str| -> u64 {
        out.lines()
            .find_map(|line| line.strip_prefix(label))
            .and_then(|rest| rest.trim().trim_end_matches('.').parse().ok())
            .unwrap_or(0)
    };
    let used = pages("Pages active:")
        + pages("Pages wired down:")
        + pages("Pages occupied by compressor:");
    Some((total, used * page))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn memory_bytes() -> Option<(u64, u64)> {
    let info = std::fs::read_to_string("/proc/meminfo").ok()?;
    let kib = |label: &str| -> Option<u64> {
        info.lines()
            .find_map(|line| line.strip_prefix(label))?
            .split_whitespace()
            .next()?
            .parse()
            .ok()
    };
    let total = kib("MemTotal:")? * 1024;
    let available = kib("MemAvailable:")? * 1024;
    Some((total, total.saturating_sub(available)))
}

#[cfg(target_os = "macos")]
fn uptime_secs() -> Option<u64> {
    let boot: libc::timeval = sysctl("kern.boottime")?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_secs();
    now.checked_sub(u64::try_from(boot.tv_sec).ok()?)
}

#[cfg(all(unix, not(target_os = "macos")))]
fn uptime_secs() -> Option<u64> {
    let uptime = std::fs::read_to_string("/proc/uptime").ok()?;
    let secs: f64 = uptime.split_whitespace().next()?.parse().ok()?;
    Some(secs as u64)
}

#[cfg(windows)]
fn memory_bytes() -> Option<(u64, u64)> {
    let mut system = sysinfo::System::new();
    system.refresh_memory();
    let total = system.total_memory();
    (total != 0).then_some((total, system.used_memory()))
}

#[cfg(windows)]
fn uptime_secs() -> Option<u64> {
    Some(sysinfo::System::uptime())
}
