//! Path canonicalization, glob matching, host validation, and operator implicit turn grant extraction.

use std::{
    collections::HashSet,
    fs,
    net::IpAddr,
    path::{Component, Path, PathBuf},
};

use rushdino_common::security::validation::is_private_ip;

use super::policy::SandboxPolicy;

const MAX_SYMLINK_HOPS: usize = 16;

/// Expands a leading `~` or `~/` using `home_dir`.
pub(crate) fn expand_tilde(raw: &str, home_dir: &Path) -> PathBuf {
    let trimmed = raw.trim();
    if trimmed == "~" {
        return home_dir.to_path_buf();
    }
    if let Some(rest) = trimmed.strip_prefix("~/") {
        return home_dir.join(rest);
    }
    #[cfg(windows)]
    if let Some(rest) = trimmed.strip_prefix("~\\") {
        return home_dir.join(rest);
    }
    PathBuf::from(trimmed)
}

/// Resolves symlinks and canonicalizes `path`.
///
/// For nonexistent target paths, canonicalizes the deepest existing ancestor (resolving
/// symlinks — including dangling symlinks — before collapsing `..` components) and joins
/// the lexically normalized tail.
pub fn canonicalize_path(path: &Path) -> PathBuf {
    canonicalize_path_bounded(path, MAX_SYMLINK_HOPS)
}

fn canonicalize_path_bounded(path: &Path, hops_left: usize) -> PathBuf {
    if let Ok(canon) = fs::canonicalize(path) {
        return canon;
    }

    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    };

    let mut resolved = PathBuf::new();
    let mut tail_mode = false;

    for comp in abs.components() {
        match comp {
            Component::Prefix(prefix) => resolved.push(prefix.as_os_str()),
            Component::RootDir => resolved.push(comp.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                if let Ok(canon) = fs::canonicalize(&resolved) {
                    resolved = canon;
                }
                resolved.pop();
                // Popping a nonexistent segment may return to an existing directory;
                // re-enable symlink resolution for subsequent segments.
                tail_mode = !resolved.exists() && fs::symlink_metadata(&resolved).is_err();
            }
            Component::Normal(part) => {
                resolved.push(part);
                if tail_mode {
                    continue;
                }
                if let Ok(canon) = fs::canonicalize(&resolved) {
                    resolved = canon;
                    continue;
                }
                if hops_left > 0
                    && let Ok(meta) = fs::symlink_metadata(&resolved)
                    && meta.file_type().is_symlink()
                    && let Ok(target) = fs::read_link(&resolved)
                {
                    let joined = if target.is_absolute() {
                        target
                    } else {
                        resolved
                            .parent()
                            .map(|parent| parent.join(&target))
                            .unwrap_or(target)
                    };
                    resolved = canonicalize_path_bounded(&joined, hops_left - 1);
                } else {
                    tail_mode = true;
                }
            }
        }
    }

    resolved
}

/// Returns true if `target` equals `rule` or is strictly inside `rule`.
pub(crate) fn path_is_within(target: &Path, rule: &Path) -> bool {
    target == rule || target.starts_with(rule)
}

/// Normalizes a path to forward-slash UTF-8 string for portable glob matching.
pub(crate) fn to_posix_string(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// Returns true if a config pattern contains glob metacharacters (`*` or `?`).
pub(crate) fn is_glob_pattern(pattern: &str) -> bool {
    pattern.contains('*') || pattern.contains('?')
}

/// A compiled custom Layer 3 rule (either a canonical path prefix or a glob pattern).
#[derive(Debug, Clone)]
pub(crate) enum PathRule {
    Prefix(PathBuf),
    Glob {
        pattern: String,
        basename_only: bool,
    },
}

impl PathRule {
    pub(crate) fn parse(raw: &str, home_dir: &Path) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        if is_glob_pattern(trimmed) {
            let expanded = if let Some(rest) = trimmed.strip_prefix("~/") {
                let canon_home = canonicalize_path(home_dir);
                format!(
                    "{}/{rest}",
                    to_posix_string(&canon_home).trim_end_matches('/')
                )
            } else {
                trimmed.replace('\\', "/")
            };
            let basename_only = !expanded.contains('/');
            Some(Self::Glob {
                pattern: expanded,
                basename_only,
            })
        } else {
            let expanded = expand_tilde(trimmed, home_dir);
            let canonical = canonicalize_path(&expanded);
            Some(Self::Prefix(canonical))
        }
    }

    pub(crate) fn matches(&self, canonical_target: &Path) -> bool {
        match self {
            Self::Prefix(canonical) => path_is_within(canonical_target, canonical),
            Self::Glob {
                pattern,
                basename_only,
            } => {
                if *basename_only {
                    canonical_target
                        .file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|name| glob_match(pattern, name))
                } else {
                    let target_str = to_posix_string(canonical_target);
                    glob_match(pattern, &target_str)
                }
            }
        }
    }
}

/// Matches a POSIX-style path glob supporting `*` (non-`/`), `**` (any segments), and `?`.
pub(crate) fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    glob_match_slice(&p, &t)
}

fn glob_match_slice(pattern: &[char], text: &[char]) -> bool {
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_pi: Option<usize> = None;
    let mut star_ti: usize = 0;

    while ti < text.len() {
        if pi + 1 < pattern.len() && pattern[pi] == '*' && pattern[pi + 1] == '*' {
            // Collapse consecutive `*` and optional following `/` for `**`.
            let mut next_pi = pi + 2;
            while next_pi < pattern.len() && pattern[next_pi] == '*' {
                next_pi += 1;
            }
            if next_pi < pattern.len() && pattern[next_pi] == '/' {
                // `**/` matches zero or more directories.
                if glob_match_slice(&pattern[next_pi + 1..], &text[ti..]) {
                    return true;
                }
                for idx in ti..text.len() {
                    if text[idx] == '/'
                        && glob_match_slice(&pattern[next_pi + 1..], &text[idx + 1..])
                    {
                        return true;
                    }
                }
                return false;
            }
            // Trailing `**` or `**suffix` matches anything including `/`.
            for idx in ti..=text.len() {
                if glob_match_slice(&pattern[next_pi..], &text[idx..]) {
                    return true;
                }
            }
            return false;
        }

        if pi < pattern.len() && pattern[pi] == '*' {
            star_pi = Some(pi);
            star_ti = ti;
            pi += 1;
        } else if pi < pattern.len()
            && ((pattern[pi] == '?' && text[ti] != '/') || pattern[pi] == text[ti])
        {
            pi += 1;
            ti += 1;
        } else if let Some(sp) = star_pi {
            if text[star_ti] == '/' {
                return false;
            }
            star_ti += 1;
            ti = star_ti;
            pi = sp + 1;
        } else {
            return false;
        }
    }

    while pi < pattern.len() && pattern[pi] == '*' {
        pi += 1;
    }
    pi == pattern.len()
}

/// Walks ancestors of `path` to find the nearest git repository root (folder containing `.git`).
pub(crate) fn find_git_repo_root(path: &Path) -> Option<PathBuf> {
    let start = if path.is_dir() { path } else { path.parent()? };
    let mut cur = Some(start);
    while let Some(dir) = cur {
        if dir.join(".git").exists() {
            return Some(canonicalize_path(dir));
        }
        cur = dir.parent();
    }
    None
}

/// Returns true if `path` is too broad to ever be granted as a blanket writable root (`/` or `$HOME`).
pub(crate) fn is_blanket_root(canonical_path: &Path, canonical_home: &Path) -> bool {
    if canonical_path.parent().is_none() {
        return true;
    }
    if canonical_path == canonical_home {
        return true;
    }
    // Also reject direct ancestors of `$HOME` (e.g. `/Users` or `/home`).
    canonical_home.starts_with(canonical_path)
}

/// Normalizes a hostname (lowercase, trimmed, unbracketed IPv6, trailing dot stripped).
pub(crate) fn normalize_host(raw: &str) -> Option<String> {
    let trimmed = raw
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if trimmed.is_empty()
        || trimmed.contains(['/', '\\', '@', '?', '#'])
        || trimmed.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    Some(trimmed)
}

/// Returns true if `host` is loopback, local, or a private/CGNAT/link-local/metadata IP literal.
pub(crate) fn is_forbidden_host(host: &str) -> bool {
    let Some(norm) = normalize_host(host) else {
        return true;
    };
    if norm == "localhost" || norm.ends_with(".localhost") || norm.ends_with(".local") {
        return true;
    }
    if let Ok(ip) = norm.parse::<IpAddr>() {
        return is_private_ip(ip);
    }
    false
}

/// Matches a normalized hostname against an allowlist pattern (exact or `*.domain.tld`).
pub(crate) fn host_matches_pattern(host: &str, pattern: &str) -> bool {
    let Some(host) = normalize_host(host) else {
        return false;
    };
    let pat = pattern.trim().trim_end_matches('.').to_ascii_lowercase();
    if pat.is_empty() {
        return false;
    }
    if let Some(suffix) = pat.strip_prefix("*.") {
        !suffix.is_empty()
            && host.len() > suffix.len() + 1
            && host.ends_with(suffix)
            && host.as_bytes()[host.len() - suffix.len() - 1] == b'.'
    } else {
        host == pat
    }
}

/// Extracts writable grant roots explicitly referenced by the Operator in direct chat text.
///
/// Rule:
/// - Only paths that exist or whose immediate parent exists are considered.
/// - If inside a git repository, grants write to the **git repo root** for this turn.
/// - Otherwise grants write to the directory itself or the file's immediate parent directory.
/// - NEVER grants Zone 0 paths, `/`, `$HOME`, or any ancestor of `$HOME`.
pub fn extract_operator_paths(text: &str, home_dir: &Path, policy: &SandboxPolicy) -> Vec<PathBuf> {
    let canonical_home = canonicalize_path(home_dir);
    let mut grants = Vec::new();
    let mut seen = HashSet::new();

    for raw_token in text.split_whitespace() {
        let Some(candidate_str) = clean_path_token(raw_token) else {
            continue;
        };
        let expanded = expand_tilde(&candidate_str, home_dir);
        let exists_or_parent_exists =
            expanded.exists() || expanded.parent().is_some_and(Path::exists);
        if !exists_or_parent_exists {
            continue;
        }
        let canon = canonicalize_path(&expanded);

        // Never grant anything pointing to a Zone 0 protected path.
        if policy.is_zone0_read_denied(&canon) || policy.is_zone0_write_denied(&canon) {
            continue;
        }

        let grant_root = if let Some(repo_root) = find_git_repo_root(&canon) {
            repo_root
        } else if canon.is_dir() {
            canon.clone()
        } else if let Some(parent) = canon.parent() {
            canonicalize_path(parent)
        } else {
            continue;
        };

        if is_blanket_root(&grant_root, &canonical_home) {
            continue;
        }
        if policy.is_zone0_read_denied(&grant_root) || policy.is_zone0_write_denied(&grant_root) {
            continue;
        }

        if seen.insert(grant_root.clone()) {
            grants.push(grant_root);
        }
    }

    grants
}

fn clean_path_token(raw: &str) -> Option<String> {
    let stripped = raw.trim_matches(['`', '"', '\'', '(', ')', '[', ']', '<', '>']);
    // Strip trailing sentence punctuation if present.
    let cleaned = stripped.trim_end_matches([',', ';', ':', '!', '?']);
    // Trim a trailing period only if it's sentence-ending (not `/.` or `/..`).
    let cleaned = if cleaned.ends_with('.') && !cleaned.ends_with("/.") && !cleaned.ends_with("..")
    {
        cleaned.trim_end_matches('.')
    } else {
        cleaned
    };

    if cleaned.starts_with("~/") || cleaned.starts_with('/') {
        // Reject protocol-like double slashes or bare `/`.
        if cleaned == "/" || cleaned.starts_with("//") {
            return None;
        }
        return Some(cleaned.to_owned());
    }
    None
}

/// Extracts public hostnames from explicit `http://` or `https://` URLs in Operator text.
/// Never returns localhost, `.local`, or private/loopback/metadata IP addresses.
pub fn extract_operator_hosts(text: &str) -> Vec<String> {
    let mut hosts = Vec::new();
    let mut seen = HashSet::new();

    let lower = text.to_ascii_lowercase();
    let mut cursor = 0usize;

    while cursor < lower.len() {
        let next_http = lower[cursor..].find("http://").map(|i| (cursor + i, 7));
        let next_https = lower[cursor..].find("https://").map(|i| (cursor + i, 8));
        let Some((start, scheme_len)) = (match (next_http, next_https) {
            (Some(a), Some(b)) => Some(if a.0 <= b.0 { a } else { b }),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        }) else {
            break;
        };

        let rest = &text[start + scheme_len..];
        let end = rest
            .find(|c: char| {
                c.is_whitespace()
                    || matches!(
                        c,
                        '"' | '\'' | '`' | '<' | '>' | ')' | ']' | '}' | ',' | ';'
                    )
            })
            .unwrap_or(rest.len());
        let after_scheme = &rest[..end];
        let authority_end = after_scheme
            .find(['/', '?', '#'])
            .unwrap_or(after_scheme.len());
        let authority = after_scheme[..authority_end].trim_end_matches(['.', '!', '?']);
        let host_port = authority
            .rsplit_once('@')
            .map_or(authority, |(_, right)| right);

        let host_raw = if let Some(bracketed) = host_port.strip_prefix('[') {
            bracketed
                .split_once(']')
                .map_or(host_port, |(inner, _)| inner)
        } else {
            host_port
                .split_once(':')
                .map_or(host_port, |(left, _)| left)
        };

        if let Some(host) = normalize_host(host_raw)
            && is_valid_host_chars(&host)
            && !is_forbidden_host(&host)
            && seen.insert(host.clone())
        {
            hosts.push(host);
        }

        cursor = start + scheme_len + end;
    }

    hosts
}

fn is_valid_host_chars(host: &str) -> bool {
    !host.is_empty()
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':'))
}
