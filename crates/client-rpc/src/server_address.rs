//! Shared defaults for clients that read the Desktop server list.
//! Validation and error messages remain specific to each client.
use std::path::PathBuf;

pub const SERVERS_PATH_ENV: &str = "RUSHDINO_DESKTOP_SERVERS_PATH";

/// Ignore blank overrides. The CLI trims a nonblank path, Desktop uses it verbatim.
pub fn servers_file_path(path: Option<&str>, config_dir: fn() -> Option<PathBuf>) -> PathBuf {
    if let Some(path) = path.filter(|p| !p.trim().is_empty()) {
        return PathBuf::from(path);
    }
    config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("rushdino-desktop")
        .join("servers.json")
}

/// Only these literal hosts default to HTTP. Explicit URLs keep their original scheme.
pub fn starts_with_loopback(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    ["localhost", "127.0.0.1", "[::1]"].iter().any(|prefix| {
        lower
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(':'))
    })
}

pub fn with_default_scheme(address: &str) -> String {
    if address.contains("://") {
        address.to_owned()
    } else if starts_with_loopback(address) {
        format!("http://{address}")
    } else {
        format!("https://{address}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_path_falls_back_only_for_blank_or_missing_overrides() {
        assert_eq!(
            servers_file_path(Some(" a "), || None),
            PathBuf::from(" a ")
        );
        assert_eq!(
            servers_file_path(Some("  "), || Some("base".into())),
            PathBuf::from("base/rushdino-desktop/servers.json")
        );
        assert_eq!(
            servers_file_path(None, || None),
            PathBuf::from("./rushdino-desktop/servers.json")
        );
    }

    #[test]
    fn implicit_http_needs_an_exact_local_host() {
        for host in ["LOCALHOST:80", "127.0.0.1", "[::1]:0"] {
            assert_eq!(with_default_scheme(host), format!("http://{host}"));
        }
        for host in [
            "localhost.example",
            "127.0.0.10",
            "[::1]remote",
            "127.0.0.2",
        ] {
            assert_eq!(with_default_scheme(host), format!("https://{host}"));
        }
        assert_eq!(
            with_default_scheme("HTTPS://localhost"),
            "HTTPS://localhost"
        );
    }
}
