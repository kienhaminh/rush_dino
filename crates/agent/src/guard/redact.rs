//! Deterministic secret redaction on tool outputs before they reach traces, storage, or LLMs.
use rushdino_common::models::ToolCall;

use super::ToolInterceptor;
use crate::react_loop::ToolOutput;

/// Scrubs private keys, API tokens, auth headers, URL credentials, and sensitive env values from
/// every tool output (both success and error payloads).
#[derive(Debug, Default, Clone, Copy)]
pub struct SecretRedactor;

impl ToolInterceptor for SecretRedactor {
    fn after(&self, _call: &ToolCall, mut output: ToolOutput) -> ToolOutput {
        output.content = redact_secrets(&output.content);
        output
    }
}

/// Redacts well-known secret formats from `input` while leaving normal code and prose untouched.
pub fn redact_secrets(input: &str) -> String {
    if input.is_empty() {
        return String::new();
    }
    let stage1 = redact_pem_blocks(input);
    let stage2 = redact_auth_headers(&stage1);
    let stage3 = redact_url_credentials(&stage2);
    let stage4 = redact_sensitive_env_lines(&stage3);
    redact_known_tokens(&stage4)
}

fn redact_pem_blocks(input: &str) -> String {
    const BEGIN_PREFIX: &str = "-----BEGIN ";
    const KEY_SUFFIX: &str = "PRIVATE KEY-----";
    const END_PREFIX: &str = "-----END ";

    if !input.contains(KEY_SUFFIX) {
        return input.to_owned();
    }

    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find(BEGIN_PREFIX) {
        out.push_str(&rest[..start]);
        let after_start = &rest[start..];
        let Some(header_end) = after_start.find('\n') else {
            if after_start.contains(KEY_SUFFIX) {
                out.push_str("[REDACTED:private_key]");
                return out;
            }
            out.push_str(after_start);
            return out;
        };
        let header_line = &after_start[..header_end];
        if !header_line.contains(KEY_SUFFIX) {
            out.push_str(header_line);
            out.push('\n');
            rest = &after_start[header_end + 1..];
            continue;
        }
        if let Some(end_rel) = after_start.find(END_PREFIX) {
            let after_end_marker = &after_start[end_rel..];
            let block_len = after_end_marker
                .find('\n')
                .map(|nl| end_rel + nl)
                .unwrap_or(after_start.len());
            out.push_str("[REDACTED:private_key]");
            rest = &after_start[block_len..];
        } else {
            out.push_str("[REDACTED:private_key]");
            return out;
        }
    }
    out.push_str(rest);
    out
}

fn redact_auth_headers(input: &str) -> String {
    let mut current = redact_scheme_tokens(input, "Bearer ", 16, "[REDACTED:auth]");
    current = redact_scheme_tokens(&current, "HMAC-SHA256 ", 16, "[REDACTED:auth]");
    current
}

fn redact_scheme_tokens(input: &str, scheme: &str, min_len: usize, replacement: &str) -> String {
    let lower = input.to_ascii_lowercase();
    let needle = scheme.to_ascii_lowercase();
    if !lower.contains(&needle) {
        return input.to_owned();
    }

    let mut out = String::with_capacity(input.len());
    let mut pos = 0usize;
    while let Some(rel) = lower[pos..].find(&needle) {
        let start = pos + rel;
        let token_start = start + scheme.len();
        let token_len = input[token_start..]
            .bytes()
            .take_while(|b| is_token_char(*b))
            .count();
        if token_len >= min_len
            && !input[token_start..token_start + token_len].starts_with("[REDACTED:")
        {
            out.push_str(&input[pos..token_start]);
            out.push_str(replacement);
            pos = token_start + token_len;
        } else {
            out.push_str(&input[pos..token_start]);
            pos = token_start;
        }
    }
    out.push_str(&input[pos..]);
    out
}

fn redact_url_credentials(input: &str) -> String {
    if !input.contains("://") || !input.contains('@') {
        return input.to_owned();
    }
    let mut out = String::with_capacity(input.len());
    let mut pos = 0usize;
    while let Some(rel) = input[pos..].find("://") {
        let authority_start = pos + rel + 3;
        out.push_str(&input[pos..authority_start]);
        let authority_end = input[authority_start..]
            .find(|c: char| {
                matches!(
                    c,
                    '/' | '?' | '#' | ' ' | '\t' | '\r' | '\n' | '"' | '\'' | ')' | ']'
                )
            })
            .map(|i| authority_start + i)
            .unwrap_or(input.len());
        let authority = &input[authority_start..authority_end];
        if let Some(at) = authority.rfind('@') {
            let userinfo = &authority[..at];
            if userinfo.contains(':') && !userinfo.contains("[REDACTED:") {
                out.push_str("[REDACTED:credentials]@");
                out.push_str(&authority[at + 1..]);
            } else {
                out.push_str(authority);
            }
        } else {
            out.push_str(authority);
        }
        pos = authority_end;
    }
    out.push_str(&input[pos..]);
    out
}

fn redact_sensitive_env_lines(input: &str) -> String {
    if !input.contains('=') {
        return input.to_owned();
    }
    let mut changed = false;
    let mut lines: Vec<String> = Vec::new();
    for line in input.split_inclusive('\n') {
        let (body, newline) = match line.strip_suffix('\n') {
            Some(stripped) => (stripped, "\n"),
            None => (line, ""),
        };
        if let Some(redacted) = redact_env_assignment(body) {
            changed = true;
            let mut s = redacted;
            s.push_str(newline);
            lines.push(s);
        } else {
            lines.push(line.to_owned());
        }
    }
    if !changed {
        return input.to_owned();
    }
    lines.concat()
}

fn redact_env_assignment(line: &str) -> Option<String> {
    let trimmed = line.trim_start();
    let without_export = trimmed
        .strip_prefix("export ")
        .unwrap_or(trimmed)
        .trim_start();
    let eq = without_export.find('=')?;
    let key = without_export[..eq].trim();
    if key.is_empty()
        || !key
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
        || !is_sensitive_env_name(key)
    {
        return None;
    }
    let raw_val = without_export[eq + 1..].trim();
    let unquoted = raw_val
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .or_else(|| {
            raw_val
                .strip_prefix('\'')
                .and_then(|s| s.strip_suffix('\''))
        })
        .unwrap_or(raw_val);
    if unquoted.len() < 8
        || unquoted.starts_with("[REDACTED:")
        || unquoted.starts_with('$')
        || matches!(
            unquoted.to_ascii_lowercase().as_str(),
            "changeme" | "example" | "placeholder" | "your_key_here" | "xxx" | "redacted"
        )
    {
        return None;
    }
    let prefix_len = line.len() - without_export.len();
    let mut out = String::with_capacity(prefix_len + key.len() + 16);
    out.push_str(&line[..prefix_len]);
    out.push_str(key);
    out.push_str("=[REDACTED:env]");
    Some(out)
}

fn is_sensitive_env_name(key: &str) -> bool {
    const EXACT: &[&str] = &[
        "RUSH_DINO_API_SECRET",
        "AWS_SECRET_ACCESS_KEY",
        "AWS_SESSION_TOKEN",
        "DATABASE_PASSWORD",
        "PRIVATE_KEY",
    ];
    if EXACT.contains(&key) {
        return true;
    }
    const SUFFIXES: &[&str] = &[
        "_API_KEY",
        "_API_SECRET",
        "_SECRET_KEY",
        "_ACCESS_TOKEN",
        "_AUTH_TOKEN",
        "_REFRESH_TOKEN",
        "_TOKEN",
        "_SECRET",
        "_PASSWORD",
    ];
    SUFFIXES.iter().any(|suffix| key.ends_with(suffix))
}

struct TokenRule {
    prefix: &'static str,
    min_total_len: usize,
    require_aws_len: bool,
}

const TOKEN_RULES: &[TokenRule] = &[
    TokenRule {
        prefix: "sk-ant-",
        min_total_len: 24,
        require_aws_len: false,
    },
    TokenRule {
        prefix: "sk-proj-",
        min_total_len: 24,
        require_aws_len: false,
    },
    TokenRule {
        prefix: "sk-or-v1-",
        min_total_len: 24,
        require_aws_len: false,
    },
    TokenRule {
        prefix: "sk-",
        min_total_len: 24,
        require_aws_len: false,
    },
    TokenRule {
        prefix: "AIza",
        min_total_len: 30,
        require_aws_len: false,
    },
    TokenRule {
        prefix: "gsk_",
        min_total_len: 24,
        require_aws_len: false,
    },
    TokenRule {
        prefix: "xai-",
        min_total_len: 24,
        require_aws_len: false,
    },
    TokenRule {
        prefix: "github_pat_",
        min_total_len: 24,
        require_aws_len: false,
    },
    TokenRule {
        prefix: "ghp_",
        min_total_len: 24,
        require_aws_len: false,
    },
    TokenRule {
        prefix: "gho_",
        min_total_len: 24,
        require_aws_len: false,
    },
    TokenRule {
        prefix: "ghu_",
        min_total_len: 24,
        require_aws_len: false,
    },
    TokenRule {
        prefix: "ghs_",
        min_total_len: 24,
        require_aws_len: false,
    },
    TokenRule {
        prefix: "glpat-",
        min_total_len: 20,
        require_aws_len: false,
    },
    TokenRule {
        prefix: "xoxb-",
        min_total_len: 20,
        require_aws_len: false,
    },
    TokenRule {
        prefix: "xoxp-",
        min_total_len: 20,
        require_aws_len: false,
    },
    TokenRule {
        prefix: "xoxa-",
        min_total_len: 20,
        require_aws_len: false,
    },
    TokenRule {
        prefix: "xoxr-",
        min_total_len: 20,
        require_aws_len: false,
    },
    TokenRule {
        prefix: "xoxs-",
        min_total_len: 20,
        require_aws_len: false,
    },
    TokenRule {
        prefix: "npm_",
        min_total_len: 24,
        require_aws_len: false,
    },
    TokenRule {
        prefix: "pypi-",
        min_total_len: 24,
        require_aws_len: false,
    },
    TokenRule {
        prefix: "AKIA",
        min_total_len: 20,
        require_aws_len: true,
    },
    TokenRule {
        prefix: "ASIA",
        min_total_len: 20,
        require_aws_len: true,
    },
];

fn redact_known_tokens(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;
    let mut changed = false;

    while i < bytes.len() {
        let prev_ok = i == 0 || !is_word_char(bytes[i - 1]);
        if prev_ok && let Some(matched_len) = match_token_at(&input[i..]) {
            out.push_str("[REDACTED:token]");
            i += matched_len;
            changed = true;
            continue;
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }

    if changed { out } else { input.to_owned() }
}

fn match_token_at(slice: &str) -> Option<usize> {
    for rule in TOKEN_RULES {
        if !slice.starts_with(rule.prefix) {
            continue;
        }
        if rule.require_aws_len {
            if slice.len() >= 20
                && slice.as_bytes()[4..20]
                    .iter()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
                && slice.as_bytes().get(20).is_none_or(|b| !is_word_char(*b))
            {
                return Some(20);
            }
            continue;
        }
        let len = slice.bytes().take_while(|b| is_token_char(*b)).count();
        if len >= rule.min_total_len {
            return Some(len);
        }
    }
    None
}

fn is_token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'+' | b'/' | b'=')
}

fn is_word_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}
