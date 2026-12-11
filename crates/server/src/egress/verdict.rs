//! What the egress log thinks of a host a bot's command connected to. In GĐ0 a verdict only
//! labels the record; nothing is blocked.

use std::net::IpAddr;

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

/// Hosts (and their subdomains) that coding work reaches every day.
const KNOWN: &[&str] = &[
    "github.com",
    "githubusercontent.com",
    "crates.io",
    "static.rust-lang.org",
    "registry.npmjs.org",
    "registry.yarnpkg.com",
    "nodejs.org",
    "pypi.org",
    "files.pythonhosted.org",
    "proxy.golang.org",
    "sum.golang.org",
    "go.dev",
    "rubygems.org",
    "dl.google.com",
];

/// Hosts (and their subdomains) whose purpose is to receive what a machine sends out.
const DENYLISTED: &[&str] = &[
    "metadata.google.internal",
    "webhook.site",
    "requestbin.com",
    "requestbin.net",
    "pipedream.net",
    "hookbin.com",
    "beeceptor.com",
    "pastebin.com",
    "transfer.sh",
    "ngrok.io",
    "ngrok.app",
    "ngrok-free.app",
    "interact.sh",
    "oast.fun",
    "oast.pro",
    "oast.live",
    "burpcollaborator.net",
];

/// Labels `host`, which resolved to `addresses`. A denylisted name wins over a private address,
/// and a private address over a known name.
pub(crate) fn classify(host: &str, addresses: &[IpAddr]) -> Verdict {
    let host = normalize(host);
    if matches_any(&host, DENYLISTED) {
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
    if matches_any(&host, KNOWN) {
        return Verdict::Known;
    }
    Verdict::New
}

/// Lower case, without a trailing dot or IPv6 brackets.
pub(crate) fn normalize(host: &str) -> String {
    host.trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.')
        .to_ascii_lowercase()
}

fn matches_any(host: &str, list: &[&str]) -> bool {
    list.iter().any(|entry| {
        host == *entry
            || host
                .strip_suffix(entry)
                .is_some_and(|prefix| prefix.ends_with('.'))
    })
}

#[cfg(test)]
#[path = "verdict_tests.rs"]
mod tests;
