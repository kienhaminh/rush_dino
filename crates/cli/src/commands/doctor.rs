// crates/cli/src/commands/doctor.rs
//
// `rushdino doctor [--remote] [--json]` — aggregates diagnostic findings and recent incidents
// from the running server and prints a structured report; `--remote` first checks, on this
// machine, what a desktop on another computer needs (the remote port or Tailscale, linger,
// clock, guard).

use colored::Colorize;
use serde_json::{json, Value};

use rushdino_common::Result;

use super::{client, print_json};

#[derive(clap::Args, Debug)]
pub struct DoctorArgs {
    /// Output raw JSON instead of human-readable text
    #[arg(long)]
    pub json: bool,
    /// Also check remote access from desktops on other computers (run it on the server)
    #[arg(long)]
    pub remote: bool,
}

pub async fn run(args: DoctorArgs) -> Result<()> {
    let remote = if args.remote {
        let config = rushdino_common::AppConfig::load()?;
        let home = rushdino_common::init::default_home_dir();
        Some(super::doctor_remote::checks(&config, &home).await)
    } else {
        None
    };
    if !args.json {
        println!("{} {}", "🩺".bold(), "RushDino Doctor".blue().bold());
        println!("{}", "========================================".dimmed());
        if let Some(checks) = &remote {
            super::doctor_remote::print(checks);
        }
    }
    let client = client()?;

    let (doctor, summary) = tokio::try_join!(
        client.get("/api/system/doctor"),
        client.get("/api/system/summary"),
    )?;

    let findings = doctor.as_array().cloned().unwrap_or_default();
    let incidents = summary["incidents"].as_array().cloned().unwrap_or_default();

    let remote_failures = remote.as_deref().map_or(0, |checks| {
        checks
            .iter()
            .filter(|check| {
                matches!(
                    check.status,
                    super::doctor_remote::Status::Fail | super::doctor_remote::Status::Warn
                )
            })
            .count()
    });
    if args.json {
        let mut report = json!({
            "findings": findings,
            "incidents": incidents,
        });
        if let Some(checks) = &remote {
            report["remote"] = checks.iter().map(|check| check.to_json()).collect();
        }
        return print_json(&report);
    }

    print_system_diagnostics(&findings);
    print_recent_incidents(&incidents);
    print_summary(&findings, remote_failures);
    Ok(())
}

/// Prints the "System Diagnostics" section.
/// Always shown — falls back to a "no issues" line when findings is empty.
fn print_system_diagnostics(findings: &[Value]) {
    println!("\n{}", "System Diagnostics".bold());
    if findings.is_empty() {
        println!("  {} No issues detected.", "✔".green());
        return;
    }

    for f in findings {
        let severity = f["severity"].as_str().unwrap_or("info");
        let title = f["title"].as_str().unwrap_or("-");
        let detail = f["detail"].as_str().unwrap_or("");
        let action = f["action"].as_str().unwrap_or("");

        let (icon, label) = severity_icon_and_label(severity);
        println!("  {} {} {}", icon, label, title.bold());
        if !detail.is_empty() {
            println!("      {}", detail.dimmed());
        }
        if !action.is_empty() {
            println!("      {}", format!("Fix: {action}").yellow());
        }
    }
}

/// Prints up to 5 recent incidents. Section is skipped when empty.
fn print_recent_incidents(incidents: &[Value]) {
    let shown: Vec<_> = incidents.iter().take(5).collect();
    if shown.is_empty() {
        return;
    }

    println!("\n{}", "Recent Incidents".bold());
    for inc in shown {
        let level = inc["level"].as_str().unwrap_or("info");
        let target = inc["target"].as_str().unwrap_or("-");
        let message = inc["message"].as_str().unwrap_or("-");
        let icon = if level == "error" {
            "✖".red()
        } else {
            "⚠".yellow()
        };
        println!(
            "  {} {} | {} | {}",
            icon,
            level.dimmed(),
            target.dimmed(),
            message
        );
    }
}

/// Prints the final summary line and separator.
fn print_summary(findings: &[Value], remote_failures: usize) {
    let error_count = findings
        .iter()
        .filter(|f| matches!(f["severity"].as_str(), Some("error") | Some("warn")))
        .count()
        + remote_failures;

    println!("\n{}", "========================================".dimmed());
    if error_count == 0 {
        println!("{} No issues found.", "✔".green());
    } else {
        println!("{} {} issues found.", "✖".red(), error_count);
    }
}

/// Returns the (icon, label) pair for a given severity string.
fn severity_icon_and_label(severity: &str) -> (colored::ColoredString, colored::ColoredString) {
    match severity {
        "error" => ("✖".red(), "[ERROR]".red()),
        "warn" => ("⚠".yellow(), "[WARN] ".yellow()),
        _ => ("✔".green(), "[INFO] ".green()),
    }
}
