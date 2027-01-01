//! Tunable constants for the RushDino CLI and OS service descriptors.
use std::time::Duration;

/// Default timeout for standard control-plane HTTP requests (status, health).
pub const HTTP_TIMEOUT: Duration = Duration::from_secs(30);

/// Extended timeout for synchronous `rushdino chat` turns that may execute tools.
pub const CHAT_TIMEOUT: Duration = Duration::from_secs(300);

/// Default `RUST_LOG` directive when running the server in foreground mode.
pub const DEFAULT_LOG_FILTER: &str = "info";

/// Environment variable overriding the RushDino server base URL.
pub const URL_ENV: &str = "RUSHDINO_URL";

/// Relative log file path under the RushDino home directory (`~/.rushdino`).
pub const LOG_REL_PATH: &str = "logs/rushdino.log";

/// macOS launchd job label and LaunchAgent plist path relative to `$HOME`.
pub const MACOS_SERVICE_LABEL: &str = "com.rushdino.agent";
pub const MACOS_PLIST_REL_PATH: &str = "Library/LaunchAgents/com.rushdino.agent.plist";

/// Linux systemd user unit name and path relative to `$XDG_CONFIG_HOME` (or `~/.config`).
pub const LINUX_SERVICE_UNIT: &str = "rushdino";
pub const LINUX_UNIT_REL_PATH: &str = "systemd/user/rushdino.service";
