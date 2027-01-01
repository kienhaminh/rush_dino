use std::path::Path;

use rushdino_cli::service::{linux, macos};

#[test]
fn renders_macos_launchd_plist_with_escaped_paths_and_foreground_start() {
    let plist = macos::render_plist(
        "/Users/me/bin/rushdino",
        "/Users/me/.rushdino/logs/rushdino.log",
        Path::new("/Users/me/work & play"),
        Path::new("/Users/me/.rushdino"),
    );

    assert!(plist.contains("<string>com.rushdino.agent</string>"));
    assert!(plist.contains("<string>/Users/me/bin/rushdino</string>"));
    assert!(plist.contains("<string>start</string><string>--foreground</string>"));
    assert!(plist.contains("<string>/Users/me/work &amp; play</string>"));
    assert!(plist.contains("<key>RUSHDINO_HOME</key><string>/Users/me/.rushdino</string>"));
}

#[test]
fn renders_linux_systemd_unit_with_optional_home_and_foreground_start() {
    let unit = linux::render_unit(
        "/usr/local/bin/rushdino",
        "/home/me/.rushdino/logs/rushdino.log",
        Path::new("/home/me"),
        Some(Path::new("/home/me/.rushdino")),
    );

    assert!(unit.contains("ExecStart=/usr/local/bin/rushdino start --foreground"));
    assert!(unit.contains("Environment=\"RUSHDINO_HOME=/home/me/.rushdino\""));
    assert!(unit.contains("StandardOutput=append:/home/me/.rushdino/logs/rushdino.log"));
    assert!(unit.contains("WorkingDirectory=/home/me"));

    let without_home = linux::render_unit(
        "/usr/local/bin/rushdino",
        "/var/log/rushdino.log",
        Path::new("/home/me"),
        None,
    );
    assert!(!without_home.contains("RUSHDINO_HOME"));
}
