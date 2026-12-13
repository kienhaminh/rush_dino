//! Hosts a bot's network traffic is judged against: the ones coding work reaches every day and
//! the ones made for receiving what a machine sends out. The egress proxy and the git broker
//! both use them.

/// Hosts (and their subdomains) that coding work reaches every day.
pub const KNOWN: &[&str] = &[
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
pub const DENYLISTED: &[&str] = &[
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

/// Lower case, without a trailing dot or IPv6 brackets.
pub fn normalize(host: &str) -> String {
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

/// Whether `host` (or a domain above it) is in [`KNOWN`].
pub fn known(host: &str) -> bool {
    matches_any(&normalize(host), KNOWN)
}

/// Whether `host` (or a domain above it) is in [`DENYLISTED`].
pub fn denylisted(host: &str) -> bool {
    matches_any(&normalize(host), DENYLISTED)
}
