use std::path::Path;

use super::{lingers, render};

#[test]
fn unit_carries_an_explicit_home() {
    let unit = render(
        "/usr/local/bin/rushdino",
        "/srv/rd/logs/rushdino.log",
        Path::new("/home/op"),
        Some(Path::new("/srv/rd")),
    );
    assert!(unit.contains("ExecStart=/usr/local/bin/rushdino start --foreground\n"));
    assert!(unit.contains("Environment=\"RUSHDINO_HOME=/srv/rd\"\n"));
    assert!(unit.contains("WorkingDirectory=/home/op\n"));
    assert!(unit.contains("WantedBy=default.target\n"));
}

#[test]
fn unit_without_an_explicit_home_sets_no_environment() {
    let unit = render("/bin/rushdino", "/tmp/log", Path::new("/home/op"), None);
    assert!(!unit.contains("Environment="));
}

#[test]
fn only_yes_means_lingering() {
    assert!(lingers("yes\n"));
    assert!(!lingers("no\n"));
    assert!(!lingers(""));
}
