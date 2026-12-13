//! Classify destinations for the egress proxy and its security log.

use std::net::IpAddr;

use rushdino_security::egress_hosts;

/// A host's label in `egress_hosts` and in the security log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// A package registry or source host coding work reaches every day.
    Known,
    /// Not seen before and not on any list.
    New,
    /// A loopback, private, link-local or cloud metadata address.
    Private,
    /// A host made for catching data sent out of a machine (request bins, tunnels, paste sites).
    Denylisted,
}

impl Verdict {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Known => "known",
            Self::New => "new",
            Self::Private => "private",
            Self::Denylisted => "denylisted",
        }
    }
}

/// The public host of this server's remote port, once it is known. A bot that connects to it
/// reaches the server from outside, as a desktop would, so it counts as a private address.
static OWN_HOST: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// Records this server's public host for [`classify`]; the first call wins.
pub(crate) fn set_own_host(host: &str) {
    let _ = OWN_HOST.set(normalize(host));
}

/// Labels `host`, which resolved to `addresses`. A denylisted name wins over a private address,
/// and a private address (or this server's own public host) over a known name.
pub(crate) fn classify(host: &str, addresses: &[IpAddr]) -> Verdict {
    let host = normalize(host);
    if egress_hosts::denylisted(&host) {
        return Verdict::Denylisted;
    }
    if is_own_host(&host, OWN_HOST.get().map(String::as_str)) {
        return Verdict::Private;
    }
    let literal = host.parse::<IpAddr>().ok();
    if literal
        .into_iter()
        .chain(addresses.iter().copied())
        .any(rushdino_security::validation::is_private_ip)
    {
        return Verdict::Private;
    }
    if egress_hosts::known(&host) {
        return Verdict::Known;
    }
    Verdict::New
}

pub(crate) use rushdino_security::egress_hosts::normalize;

fn is_own_host(host: &str, own: Option<&str>) -> bool {
    own.is_some_and(|own| !own.is_empty() && host == own)
}

#[cfg(test)]
#[path = "verdict_tests.rs"]
mod tests;
