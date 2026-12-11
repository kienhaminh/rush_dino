//! Shuts out an address that keeps failing to sign on the remote port: after [`LIMIT`] failures
//! within [`WINDOW`] it gets nothing but `429` for [`BLOCK`]. A bad signature, a missing or
//! operator signature and a refused connect code count; a stale time or a device the server
//! does not know do not, so a desktop with a wrong clock or a revoked key cannot shut out the
//! other desktops behind the same address.

use std::{
    collections::HashMap,
    net::IpAddr,
    sync::Mutex,
    time::{Duration, Instant},
};

pub(crate) const WINDOW: Duration = Duration::from_secs(5 * 60);
pub(crate) const LIMIT: u32 = 20;
pub(crate) const BLOCK: Duration = Duration::from_secs(15 * 60);
/// Addresses tracked at most; past it, the oldest quiet ones are forgotten first.
const MAX_TRACKED: usize = 10_000;

#[derive(Debug, Clone, Copy)]
struct Entry {
    window_start: Instant,
    failures: u32,
    blocked_until: Option<Instant>,
}

#[derive(Default)]
pub(crate) struct Lockout {
    entries: Mutex<HashMap<IpAddr, Entry>>,
}

impl Lockout {
    /// How long `ip` is still shut out, if it is.
    pub(crate) fn blocked_for(&self, ip: IpAddr, now: Instant) -> Option<Duration> {
        let entries = self.entries.lock().expect("lockout lock");
        let until = entries.get(&ip)?.blocked_until?;
        (until > now).then(|| until - now)
    }

    /// Every address shut out now, with how long it still is, longest first.
    pub(crate) fn blocked(&self, now: Instant) -> Vec<(IpAddr, Duration)> {
        let entries = self.entries.lock().expect("lockout lock");
        let mut blocked: Vec<(IpAddr, Duration)> = entries
            .iter()
            .filter_map(|(ip, entry)| {
                let until = entry.blocked_until.filter(|until| *until > now)?;
                Some((*ip, until - now))
            })
            .collect();
        blocked.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        blocked
    }

    /// Counts one failure from `ip`; returns the failure count when this one shuts it out.
    pub(crate) fn record_failure(&self, ip: IpAddr, now: Instant) -> Option<u32> {
        let mut entries = self.entries.lock().expect("lockout lock");
        if entries.len() >= MAX_TRACKED && !entries.contains_key(&ip) {
            forget_quiet(&mut entries, now);
            if entries.len() >= MAX_TRACKED {
                return None;
            }
        }
        let entry = entries.entry(ip).or_insert(Entry {
            window_start: now,
            failures: 0,
            blocked_until: None,
        });
        if entry.blocked_until.is_some_and(|until| until > now) {
            return None;
        }
        if now.duration_since(entry.window_start) > WINDOW || entry.blocked_until.is_some() {
            *entry = Entry {
                window_start: now,
                failures: 0,
                blocked_until: None,
            };
        }
        entry.failures += 1;
        if entry.failures < LIMIT {
            return None;
        }
        entry.blocked_until = Some(now + BLOCK);
        Some(entry.failures)
    }
}

/// Drops addresses neither shut out nor inside a failure window.
fn forget_quiet(entries: &mut HashMap<IpAddr, Entry>, now: Instant) {
    entries.retain(|_, entry| {
        entry.blocked_until.is_some_and(|until| until > now)
            || now.duration_since(entry.window_start) <= WINDOW
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const IP: IpAddr = IpAddr::V4(std::net::Ipv4Addr::new(203, 0, 113, 7));
    const OTHER: IpAddr = IpAddr::V4(std::net::Ipv4Addr::new(203, 0, 113, 8));

    #[test]
    fn twenty_failures_in_five_minutes_shut_an_address_out_for_fifteen() {
        let lockout = Lockout::default();
        let start = Instant::now();
        for n in 1..LIMIT {
            assert_eq!(lockout.record_failure(IP, start), None, "failure {n}");
        }
        assert_eq!(lockout.blocked_for(IP, start), None);
        assert_eq!(lockout.record_failure(IP, start), Some(LIMIT));
        assert_eq!(lockout.blocked_for(IP, start), Some(BLOCK));
        assert_eq!(lockout.blocked_for(OTHER, start), None);
        assert_eq!(lockout.blocked(start), vec![(IP, BLOCK)]);
        assert!(lockout.blocked(start + BLOCK).is_empty());
        // Failures while shut out neither extend the block nor report it again.
        assert_eq!(lockout.record_failure(IP, start + BLOCK / 2), None);
        assert_eq!(lockout.blocked_for(IP, start + BLOCK / 2), Some(BLOCK / 2));
        assert_eq!(lockout.blocked_for(IP, start + BLOCK), None);
        // After the block a new window starts from nothing.
        assert_eq!(lockout.record_failure(IP, start + BLOCK), None);
    }

    #[test]
    fn failures_spread_wider_than_the_window_never_shut_out() {
        let lockout = Lockout::default();
        let start = Instant::now();
        for n in 0..(LIMIT * 3) {
            let at = start + WINDOW / 10 * n;
            assert_eq!(lockout.record_failure(IP, at), None, "failure {n}");
        }
    }
}
