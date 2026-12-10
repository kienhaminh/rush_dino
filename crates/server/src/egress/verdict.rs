//! What the egress log thinks of a host a bot's command connected to. In GĐ0 a verdict only
//! labels the record; nothing is blocked.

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

/// Labels `host`, which resolved to `addresses`. A denylisted name wins over a private address,
/// and a private address over a known name.
pub(crate) fn classify(host: &str, addresses: &[IpAddr]) -> Verdict {
    let host = normalize(host);
    if egress_hosts::denylisted(&host) {
        return Verdict::Denylisted;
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

#[cfg(test)]
#[path = "verdict_tests.rs"]
mod tests;
