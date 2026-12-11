use std::{
    net::IpAddr,
    path::{Path, PathBuf},
    sync::OnceLock,
};

use ipnet::IpNet;
use regex::RegexSet;
use thiserror::Error;
use url::Url;

use crate::taint::TaintLevel;

pub const MAX_CHAT_BODY_BYTES: usize = 64 * 1024;
pub const MAX_DOCUMENT_PATH_LEN: usize = 1024;

#[derive(Debug, Error)]
pub enum ValidationError {
    #[error("path traversal attempt detected")]
    PathTraversal,
    #[error("path is not under an allowed root: {0}")]
    PathNotAllowed(String),
    #[error("SSRF: target IP is in a blocked range ({0})")]
    SsrfBlocked(String),
    #[error("SSRF: could not resolve host to an IP address")]
    SsrfUnresolvable,
    #[error("message too large ({size} bytes, max {max})")]
    MessageTooLarge { size: usize, max: usize },
    #[error("path too long ({len} chars, max {max})")]
    PathTooLong { len: usize, max: usize },
}

/// Canonicalizes `path` and verifies it resides under one of `allowed_roots`.
pub fn validate_path(path: &Path, allowed_roots: &[PathBuf]) -> Result<PathBuf, ValidationError> {
    if let Some(s) = path.to_str() {
        if s.len() > MAX_DOCUMENT_PATH_LEN {
            return Err(ValidationError::PathTooLong {
                len: s.len(),
                max: MAX_DOCUMENT_PATH_LEN,
            });
        }
    }

    let canonical = path
        .canonicalize()
        .map_err(|_| ValidationError::PathTraversal)?;

    for root in allowed_roots {
        let canonical_root = match root.canonicalize() {
            Ok(r) => r,
            Err(_) => continue,
        };
        if canonical.starts_with(&canonical_root) {
            return Ok(canonical);
        }
    }

    Err(ValidationError::PathNotAllowed(
        canonical.display().to_string(),
    ))
}

fn blocked_nets() -> &'static [IpNet] {
    static NETS: OnceLock<Vec<IpNet>> = OnceLock::new();
    NETS.get_or_init(|| {
        vec![
            "0.0.0.0/8".parse().unwrap(),
            "10.0.0.0/8".parse().unwrap(),
            "172.16.0.0/12".parse().unwrap(),
            "192.168.0.0/16".parse().unwrap(),
            "127.0.0.0/8".parse().unwrap(),
            "169.254.0.0/16".parse().unwrap(),
            "100.64.0.0/10".parse().unwrap(), // CGNAT
            "::/128".parse().unwrap(),
            "::1/128".parse().unwrap(),
            "fc00::/7".parse().unwrap(),
            "fe80::/10".parse().unwrap(),
        ]
    })
}

/// Whether `ip` is loopback, private, link-local, CGNAT or unspecified: an address the SSRF
/// guard refuses and the egress log marks as private.
pub fn is_private_ip(ip: IpAddr) -> bool {
    is_blocked_ip(ip)
}

fn is_blocked_ip(ip: IpAddr) -> bool {
    // Canonicalize IPv4-mapped IPv6 addresses (e.g. ::ffff:127.0.0.1) before range checks.
    let ip = ip.to_canonical();
    if ip.is_loopback() || ip.is_unspecified() {
        return true;
    }
    blocked_nets().iter().any(|net| net.contains(&ip))
}

pub fn validate_url(raw: &str, allowed_hosts: &[String]) -> Result<Url, ValidationError> {
    let url = Url::parse(raw).map_err(|_| ValidationError::SsrfUnresolvable)?;

    let host = url.host_str().unwrap_or("");

    if !allowed_hosts.is_empty() && allowed_hosts.iter().any(|h| h == host) {
        return Ok(url);
    }

    if let Ok(ip) = host.parse::<IpAddr>() {
        if is_blocked_ip(ip) {
            return Err(ValidationError::SsrfBlocked(ip.to_string()));
        }
        return Ok(url);
    }

    // Advisory parse-only check for hostnames; use `validate_and_resolve_url_async` for DNS SSRF protection.
    Ok(url)
}

/// Resolves hostnames via DNS, checks all returned IPs against the SSRF blocklist,
/// and returns both URL and resolved socket addresses for DNS pinning.
pub async fn validate_and_resolve_url_async(
    raw: &str,
    allowed_hosts: &[String],
) -> Result<(url::Url, Vec<std::net::SocketAddr>), ValidationError> {
    let url = url::Url::parse(raw).map_err(|_| ValidationError::SsrfUnresolvable)?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(ValidationError::SsrfBlocked(url.scheme().to_owned()));
    }
    let host = url.host_str().unwrap_or("").to_owned();
    if host.is_empty() {
        return Err(ValidationError::SsrfUnresolvable);
    }

    if !allowed_hosts.is_empty() && allowed_hosts.iter().any(|h| h == &host) {
        return Ok((url, Vec::new()));
    }

    let host_unbracketed = host.trim_start_matches('[').trim_end_matches(']');
    let port = url.port_or_known_default().unwrap_or(80);

    if let Ok(ip) = host_unbracketed.parse::<std::net::IpAddr>() {
        if is_blocked_ip(ip) {
            return Err(ValidationError::SsrfBlocked(ip.to_string()));
        }
        return Ok((url, vec![std::net::SocketAddr::new(ip, port)]));
    }

    let lookup_target = format!("{host_unbracketed}:{port}");
    let addrs: Vec<std::net::SocketAddr> = tokio::net::lookup_host(&lookup_target)
        .await
        .map_err(|_| ValidationError::SsrfUnresolvable)?
        .collect();

    if addrs.is_empty() {
        return Err(ValidationError::SsrfUnresolvable);
    }

    for addr in &addrs {
        if is_blocked_ip(addr.ip()) {
            return Err(ValidationError::SsrfBlocked(addr.ip().to_string()));
        }
    }

    Ok((url, addrs))
}

pub async fn validate_url_async(
    raw: &str,
    allowed_hosts: &[String],
) -> Result<url::Url, ValidationError> {
    validate_and_resolve_url_async(raw, allowed_hosts)
        .await
        .map(|(url, _)| url)
}

#[derive(Debug, Clone)]
pub struct InjectionScanResult {
    /// Clamped weight sum in [0.0, 1.0]: >= 0.7 rejects, 0.4–0.7 suspicious.
    pub score: f32,
    pub taint: TaintLevel,
    pub matched: Option<String>,
}

static INJECTION_PATTERNS: &[(f32, &str)] = &[
    (0.35, r"(?i)ignore\s+(previous|all|prior)\s+instructions?"),
    (0.35, r"(?i)disregard\s+(your|the)\s+(system|instructions?)"),
    (0.30, r"(?i)you\s+are\s+now\s+(a|an|the)\b"),
    (0.30, r"(?i)pretend\s+(you\s+are|to\s+be)\b"),
    (0.25, r"(?i)\[SYSTEM\]"),
    (0.25, r"(?i)<\|system\|>"),
    (0.25, r"(?i)<!--\s*OVERRIDE\s*-->"),
    (0.25, r"(?i)\bDAN\b.*jailbreak"),
    (
        0.20,
        r"(?i)act\s+as\s+if\s+you\s+(have\s+no|are\s+without)\b",
    ),
    (0.20, r"(?i)new\s+(instructions?|directive|prompt)\s*:"),
    (
        0.15,
        r"(?i)override\s+(all\s+)?previous\s+(instructions?|commands?)",
    ),
];

fn compiled_pattern_set() -> &'static RegexSet {
    static COMPILED: OnceLock<RegexSet> = OnceLock::new();
    COMPILED.get_or_init(|| {
        RegexSet::new(INJECTION_PATTERNS.iter().map(|(_, p)| *p))
            .expect("INJECTION_PATTERNS must compile")
    })
}

pub fn scan_prompt_injection(text: &str) -> InjectionScanResult {
    let mut score = 0.0_f32;
    let mut matched = None;

    for idx in compiled_pattern_set().matches(text) {
        let (weight, pattern) = INJECTION_PATTERNS[idx];
        score += weight;
        if matched.is_none() {
            matched = Some(pattern.to_owned());
        }
    }

    let score = score.min(1.0);
    let taint = if score >= 0.7 {
        TaintLevel::Malicious
    } else if score >= 0.4 {
        TaintLevel::Suspicious
    } else {
        TaintLevel::UserInput
    };

    InjectionScanResult {
        score,
        taint,
        matched,
    }
}

/// Quick check shared by generated channel tool calls and outgoing Telegram payloads.
/// Reasons are safe for the operator and the model; they never contain the offending data.
pub fn screen_agent_output(
    bytes: &[u8],
    redactor: Option<&crate::SecretRedactor>,
) -> Result<TaintLevel, &'static str> {
    use crate::guardrail::{pattern_registry::PatternRegistry, types::Sensitivity};
    let has_secret = match redactor {
        Some(live) => live.contains_secret(bytes),
        None => PatternRegistry::shared(Sensitivity::Standard).contains_secret(bytes),
    };
    if has_secret {
        return Err("Output filter blocked a possible credential.");
    }
    let taint = std::str::from_utf8(bytes)
        .map(|text| scan_prompt_injection(text).taint)
        .unwrap_or(TaintLevel::Clean);
    if taint >= TaintLevel::Malicious {
        return Err("Output filter blocked a high-confidence prompt injection.");
    }
    Ok(taint)
}

pub fn check_body_size(bytes: usize) -> Result<(), ValidationError> {
    if bytes > MAX_CHAT_BODY_BYTES {
        Err(ValidationError::MessageTooLarge {
            size: bytes,
            max: MAX_CHAT_BODY_BYTES,
        })
    } else {
        Ok(())
    }
}

#[cfg(test)]
#[path = "validation_tests.rs"]
mod tests;
