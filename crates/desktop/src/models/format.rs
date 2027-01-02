//! Canonical formatting and URL percent-encoding helpers shared across desktop models and views.

use std::fmt::Write as _;

/// Formats a byte count as `"512 B"`, `"2 KB"`, `"2.5 MB"`, or `"1.2 GB"`.
pub fn human_size(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = KB * 1024;
    const GB: u64 = MB * 1024;
    if bytes < KB {
        format!("{bytes} B")
    } else if bytes < MB {
        format!("{} KB", (bytes as f64 / KB as f64).round() as u64)
    } else if bytes < GB {
        format!("{:.1} MB", bytes as f64 / MB as f64)
    } else {
        format!("{:.1} GB", bytes as f64 / GB as f64)
    }
}

fn elapsed_secs(rfc3339: &str, now_secs: i64) -> Option<i64> {
    let at = chrono::DateTime::parse_from_rfc3339(rfc3339).ok()?;
    Some((now_secs - at.timestamp()).max(0))
}

/// Compact relative time (`"now"`, `"5m"`, `"1h"`, `"yesterday"`, `"3d"`) for an RFC 3339 timestamp.
/// Returns an empty string when `rfc3339` cannot be parsed.
pub fn ago(rfc3339: &str, now: chrono::DateTime<chrono::Utc>) -> String {
    let Some(secs) = elapsed_secs(rfc3339, now.timestamp()) else {
        return String::new();
    };
    match secs {
        0..60 => "now".to_owned(),
        60..3_600 => format!("{}m", secs / 60),
        3_600..86_400 => format!("{}h", secs / 3_600),
        86_400..172_800 => "yesterday".to_owned(),
        _ => format!("{}d", secs / 86_400),
    }
}

/// Verbose relative time (`"just now"`, `"5 min ago"`, `"3 h ago"`, `"yesterday"`, `"4 days ago"`)
/// for an RFC 3339 timestamp. Returns `at` unchanged when it cannot be parsed.
pub fn ago_verbose(at: &str, now_secs: i64) -> String {
    let Some(secs) = elapsed_secs(at, now_secs) else {
        return at.to_owned();
    };
    match secs {
        0..120 => "just now".to_owned(),
        120..3_600 => format!("{} min ago", secs / 60),
        3_600..86_400 => format!("{} h ago", secs / 3_600),
        86_400..172_800 => "yesterday".to_owned(),
        _ => format!("{} days ago", secs / 86_400),
    }
}

/// Percent-encodes one URL path or query segment, leaving RFC 3986 unreserved bytes intact.
pub fn path_segment(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(*byte as char);
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// Strictly decodes `%XX` escapes; returns `None` when malformed or not valid UTF-8.
pub(crate) fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = text.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Lossily decodes `%XX` escapes, leaving malformed `%` sequences intact and falling back to
/// `text` if the decoded bytes are not valid UTF-8.
pub(crate) fn percent_decode_lossy(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = (bytes[at] == b'%')
            .then(|| text.get(at + 1..at + 3))
            .flatten();
        match hex.and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
            Some(byte) => {
                out.push(byte);
                at += 3;
            }
            None => {
                out.push(bytes[at]);
                at += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn human_size_formats_bytes_kb_mb_and_gb() {
        for (bytes, expected) in [
            (0, "0 B"),
            (512, "512 B"),
            (1024, "1 KB"),
            (1536, "2 KB"),
            (2 * 1024 * 1024 + 512 * 1024, "2.5 MB"),
            (2 * 1024 * 1024 * 1024, "2.0 GB"),
        ] {
            assert_eq!(human_size(bytes), expected, "{bytes}");
        }
    }

    #[test]
    fn ago_and_ago_verbose_preserve_exact_contracts() {
        let now = chrono::DateTime::parse_from_rfc3339("2026-12-11T10:00:00Z")
            .unwrap()
            .with_timezone(&chrono::Utc);
        for (ts, expected) in [
            ("2026-12-11T09:59:30Z", "now"),
            ("2026-12-11T09:55:00Z", "5m"),
            ("2026-12-11T07:00:00Z", "3h"),
            ("2026-12-10T09:00:00Z", "yesterday"),
            ("2026-12-06T10:00:00Z", "5d"),
            ("not a time", ""),
        ] {
            assert_eq!(ago(ts, now), expected, "{ts}");
        }

        let now_secs = now.timestamp();
        for (ts, expected) in [
            ("2026-12-11T09:59:30Z", "just now"),
            ("2026-12-11T09:55:00.123Z", "5 min ago"),
            ("2026-12-11T07:00:00Z", "3 h ago"),
            ("2026-12-10T09:00:00Z", "yesterday"),
            ("2026-12-06T10:00:00Z", "5 days ago"),
            ("not a time", "not a time"),
        ] {
            assert_eq!(ago_verbose(ts, now_secs), expected, "{ts}");
        }
    }

    #[test]
    fn percent_encoding_and_decoding_round_trip() {
        let encoded = path_segment("notes/hello world+100%.md");
        assert_eq!(encoded, "notes%2Fhello%20world%2B100%25.md");
        assert_eq!(
            percent_decode(&encoded).as_deref(),
            Some("notes/hello world+100%.md")
        );
        assert_eq!(percent_decode("bad%ZZ"), None);
        assert_eq!(percent_decode_lossy("bad%ZZ%20ok"), "bad%ZZ ok");
    }
}
