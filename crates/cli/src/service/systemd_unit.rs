//! The systemd user unit that runs the server.
#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use std::path::Path;

/// Renders the unit. An explicit `RUSHDINO_HOME` is carried into the service so it
/// runs on the home the operator initialized.
pub fn render(binary: &str, log: &str, working_dir: &Path, rushdino_home: Option<&Path>) -> String {
    let environment = rushdino_home
        .map(|home| format!("Environment=\"RUSHDINO_HOME={}\"\n", home.display()))
        .unwrap_or_default();
    format!(
        "[Unit]\n\
Description=RushDino AI Agent\n\
After=network-online.target\n\
Wants=network-online.target\n\
\n\
[Service]\n\
Type=simple\n\
ExecStart={binary} start --managed\n\
{environment}\
Restart=on-failure\n\
RestartSec=5\n\
TimeoutStopSec=60\n\
StandardOutput=append:{log}\n\
StandardError=append:{log}\n\
WorkingDirectory={working_dir}\n\
\n\
[Install]\n\
WantedBy=default.target\n",
        working_dir = working_dir.display()
    )
}

/// Whether `loginctl show-user --property=Linger --value` reported lingering.
pub fn lingers(loginctl_output: &str) -> bool {
    loginctl_output.trim() == "yes"
}

#[cfg(test)]
#[path = "systemd_unit_tests.rs"]
mod tests;
