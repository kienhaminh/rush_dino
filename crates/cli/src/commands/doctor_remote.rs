//! `rushdino doctor --remote`: checks, run on the server machine itself, that a desktop on
//! another computer can reach this server (its remote port, or Tailscale) and that bots run
//! under the shell guard.

use std::{path::Path, process::Command, time::Duration};

use colored::Colorize;
use serde_json::{json, Value};

use rushdino_common::{config::RemoteMode, AppConfig};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Ok,
    Warn,
    Fail,
    Skip,
}

#[derive(Debug, Clone)]
pub struct Check {
    pub name: &'static str,
    pub status: Status,
    pub detail: String,
    pub fix: Option<String>,
}

impl Check {
    fn new(name: &'static str, status: Status, detail: impl Into<String>) -> Self {
        Self {
            name,
            status,
            detail: detail.into(),
            fix: None,
        }
    }

    fn fix(mut self, fix: impl Into<String>) -> Self {
        self.fix = Some(fix.into());
        self
    }

    pub fn to_json(&self) -> Value {
        json!({
            "name": self.name,
            "status": format!("{:?}", self.status).to_lowercase(),
            "detail": self.detail,
            "fix": self.fix,
        })
    }
}

/// Every remote-access check, in the order a person fixes them. `home` holds the certificate
/// the remote port makes.
pub async fn checks(config: &AppConfig, home: &Path) -> Vec<Check> {
    let mut checks = Vec::new();
    let remote_port = config.remote.mode != RemoteMode::Off;
    if remote_port {
        remote_port_checks(config, home, &mut checks).await;
    } else {
        checks.push(
            Check::new(
                "Remote port",
                Status::Skip,
                "off: desktops on other computers need Tailscale",
            )
            .fix("rushdino init --remote opens it, then restart the server"),
        );
    }
    // With the remote port Tailscale is optional; without it, it is the way in.
    let tailnet = tailscale_checks(config.port, !remote_port, &mut checks);
    if let Some(name) = tailnet {
        checks.push(tailnet_https(&name).await);
    }
    checks.push(linger());
    checks.push(clock().await);
    checks.push(shell_guard());
    checks
}

/// The remote port answers on this machine with the certificate desktops pin, and at the
/// address connect codes carry.
async fn remote_port_checks(config: &AppConfig, home: &Path, checks: &mut Vec<Check>) {
    let remote = &config.remote;
    let tls = remote.mode == RemoteMode::Tls;
    let host = match remote.host.parse::<std::net::IpAddr>() {
        Ok(ip) if ip.is_unspecified() => "127.0.0.1".to_owned(),
        Ok(std::net::IpAddr::V6(ip)) => format!("[{ip}]"),
        _ => remote.host.clone(),
    };
    let scheme = if tls { "https" } else { "http" };
    let local = format!("{scheme}://{host}:{}/healthz", remote.port);
    // The pin of the certificate the server made; an operator's own certificate is not pinned.
    let made_pin = (tls && remote.tls_cert.is_none())
        .then(|| std::fs::read(home.join("tls/server-cert.pem")).ok())
        .flatten()
        .and_then(|pem| rushdino_security::tls_pin::pem_certificate_pin(&pem));
    match fetch_health(&local, tls).await {
        Ok(served) if made_pin.is_some() && served != made_pin => checks.push(
            Check::new(
                "Remote port",
                Status::Fail,
                format!(
                    "{local} serves another certificate than {}",
                    home.join("tls/server-cert.pem").display()
                ),
            )
            .fix("restart the server (rushdino restart)"),
        ),
        Ok(_) => checks.push(Check::new(
            "Remote port",
            Status::Ok,
            match &made_pin {
                Some(pin) => format!(
                    "{} on port {}, certificate {pin}",
                    remote.mode.as_str(),
                    remote.port
                ),
                None => format!("{} on port {}", remote.mode.as_str(), remote.port),
            },
        )),
        Err(error) => checks.push(
            Check::new(
                "Remote port",
                Status::Fail,
                format!("{local} does not answer: {error}"),
            )
            .fix("start the server (rushdino start); after `rushdino init --remote` restart it"),
        ),
    }

    let public = remote
        .public_url
        .clone()
        .filter(|url| !url.trim().is_empty())
        .or_else(|| {
            std::env::var("RAILWAY_PUBLIC_DOMAIN")
                .ok()
                .filter(|domain| !domain.trim().is_empty())
                .map(|domain| format!("https://{}", domain.trim()))
        });
    let Some(public) = public else {
        let status = if tls { Status::Ok } else { Status::Warn };
        let detail = if tls {
            "connect codes carry this machine's own address"
        } else {
            "unknown: connect codes leave it out and desktops ask for it"
        };
        checks.push(Check::new("Remote address", status, detail).fix(format!(
            "set it with rushdino init --remote --url https://<address>:{}",
            remote.port
        )));
        return;
    };
    let url = format!("{}/healthz", public.trim_end_matches('/'));
    // An edge proxy serves a certificate a public CA signed; checked as a desktop checks it.
    match fetch_health(&url, made_pin.is_some()).await {
        Ok(served) if made_pin.is_some() && served != made_pin => checks.push(
            Check::new(
                "Remote address",
                Status::Fail,
                format!("{public} serves another certificate than the remote port"),
            )
            .fix("point the address at this machine's remote port, without a proxy in front"),
        ),
        Ok(_) => checks.push(Check::new(
            "Remote address",
            Status::Ok,
            format!("{public} answers"),
        )),
        // A router often does not loop a machine's own public address back to it.
        Err(error) => checks.push(
            Check::new(
                "Remote address",
                Status::Warn,
                format!("{public} is not reachable from this machine: {error}"),
            )
            .fix(format!(
                "open TCP {} in the firewall and the router, then try the address from another computer",
                remote.port
            )),
        ),
    }
}

/// `GET` a health check; with `own_certificate` any certificate is taken and its pin returned.
async fn fetch_health(url: &str, own_certificate: bool) -> Result<Option<String>, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(8))
        .danger_accept_invalid_certs(own_certificate)
        .tls_info(own_certificate)
        .build()
        .map_err(|error| error.to_string())?;
    let response = client
        .get(url)
        .send()
        .await
        .map_err(|error| error.to_string())?;
    if !response.status().is_success() {
        return Err(format!("HTTP {}", response.status().as_u16()));
    }
    Ok(response
        .extensions()
        .get::<reqwest::tls::TlsInfo>()
        .and_then(|info| info.peer_certificate())
        .and_then(rushdino_security::tls_pin::certificate_pin))
}

/// Tailscale up, the Serve rule on HTTPS 443 pointing at the API, and no Funnel. Returns the
/// machine's tailnet name when Serve is set up. When it is not `required`, a machine without
/// Tailscale skips it.
fn tailscale_checks(port: u16, required: bool, checks: &mut Vec<Check>) -> Option<String> {
    let status = match run_json("tailscale", &["status", "--json", "--peers=false"]) {
        Ok(status) => status,
        Err(error) if !required => {
            checks.push(Check::new(
                "Tailscale",
                Status::Skip,
                format!("not used ({error}); desktops use the remote port"),
            ));
            return None;
        }
        Err(error) => {
            checks.push(Check::new("Tailscale", Status::Fail, error).fix(
                    "install Tailscale (https://tailscale.com/download) and run `tailscale up`, or open the remote port with `rushdino init --remote`",
                ));
            return None;
        }
    };
    let state = status["BackendState"].as_str().unwrap_or("unknown");
    if state != "Running" {
        checks.push(
            Check::new("Tailscale", Status::Fail, format!("state: {state}"))
                .fix("run `sudo tailscale up` (or set TS_AUTHKEY in a container) and log in"),
        );
        return None;
    }
    let name = status["Self"]["DNSName"]
        .as_str()
        .map(|name| name.trim_end_matches('.').to_ascii_lowercase())
        .unwrap_or_default();
    if name.is_empty() {
        checks.push(
            Check::new(
                "Tailscale",
                Status::Fail,
                "this machine has no MagicDNS name",
            )
            .fix("enable MagicDNS in the Tailscale admin console"),
        );
        return None;
    }
    checks.push(Check::new("Tailscale", Status::Ok, format!("up as {name}")));

    let serve = match run_json("tailscale", &["serve", "status", "--json"]) {
        Ok(serve) => serve,
        Err(error) => {
            checks.push(Check::new("Tailscale Serve", Status::Fail, error));
            return None;
        }
    };
    match serve_rule(&serve, &name, port) {
        ServeRule::Proxies { funnel: false } => checks.push(Check::new(
            "Tailscale Serve",
            Status::Ok,
            format!("https://{name} → 127.0.0.1:{port}"),
        )),
        ServeRule::Proxies { funnel: true } => checks.push(
            Check::new(
                "Tailscale Serve",
                Status::Fail,
                "Funnel publishes the API to the whole internet",
            )
            .fix("sudo tailscale funnel --https=443 off"),
        ),
        ServeRule::Missing => checks.push(
            Check::new(
                "Tailscale Serve",
                Status::Fail,
                format!("nothing serves https://{name} from 127.0.0.1:{port}"),
            )
            .fix(format!(
                "rushdino init --remote --tailnet, or: tailscale serve --bg --https=443 http://127.0.0.1:{port}"
            )),
        ),
    }
    Some(name)
}

#[derive(Debug, PartialEq, Eq)]
pub enum ServeRule {
    Proxies { funnel: bool },
    Missing,
}

/// Whether `tailscale serve status --json` proxies `https://<name>:443/` to the API port.
pub fn serve_rule(serve: &Value, name: &str, port: u16) -> ServeRule {
    let host = format!("{name}:443");
    let target = format!("http://127.0.0.1:{port}");
    let proxies = serve["Web"][&host]["Handlers"]["/"]["Proxy"]
        .as_str()
        .is_some_and(|proxy| proxy.trim_end_matches('/') == target);
    if !proxies {
        return ServeRule::Missing;
    }
    ServeRule::Proxies {
        funnel: serve["AllowFunnel"][&host].as_bool().unwrap_or(false),
    }
}

/// `/healthz` through the tailnet name, as a desktop reaches it.
async fn tailnet_https(name: &str) -> Check {
    let url = format!("https://{name}/healthz");
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(8))
        .build();
    let result = match client {
        Ok(client) => client.get(&url).send().await,
        Err(error) => return Check::new("HTTPS on the tailnet", Status::Warn, error.to_string()),
    };
    match result {
        Ok(response) if response.status().is_success() => {
            Check::new("HTTPS on the tailnet", Status::Ok, format!("{url} answers"))
        }
        Ok(response) => Check::new(
            "HTTPS on the tailnet",
            Status::Fail,
            format!("{url} answered {}", response.status()),
        ),
        // A container on userspace networking cannot reach its own tailnet address.
        Err(error) => Check::new(
            "HTTPS on the tailnet",
            Status::Warn,
            format!("{url} is not reachable from this machine: {error}"),
        )
        .fix("open the address from a computer in the tailnet; if Tailscale asked to enable HTTPS or Serve for the tailnet, do that once"),
    }
}

/// The service keeps running after logout and starts at boot.
fn linger() -> Check {
    if !cfg!(target_os = "linux") || !std::path::Path::new("/run/systemd/system").exists() {
        return Check::new("Linger", Status::Skip, "not a systemd machine");
    }
    let Some(user) = std::env::var_os("USER").and_then(|user| user.into_string().ok()) else {
        return Check::new("Linger", Status::Skip, "USER is not set");
    };
    let output = Command::new("loginctl")
        .args(["show-user", &user, "--property=Linger", "--value"])
        .output();
    match output {
        Ok(output)
            if crate::service::systemd_unit::lingers(&String::from_utf8_lossy(&output.stdout)) =>
        {
            Check::new("Linger", Status::Ok, format!("on for {user}"))
        }
        _ => Check::new(
            "Linger",
            Status::Fail,
            format!("off for {user}: the server stops at logout and does not start at boot"),
        )
        .fix(format!("sudo loginctl enable-linger {user}")),
    }
}

/// Signed requests carry a timestamp the server accepts within a minute of its own clock.
async fn clock() -> Check {
    let response = reqwest::Client::builder()
        .timeout(Duration::from_secs(8))
        .build()
        .map(|client| client.head("https://api.github.com/").send());
    let date = match response {
        Ok(request) => request
            .await
            .ok()
            .and_then(|response| response.headers().get("date").cloned()),
        Err(_) => None,
    };
    let Some(date) = date.and_then(|date| date.to_str().ok().map(str::to_owned)) else {
        return Check::new(
            "Clock",
            Status::Skip,
            "could not read the time from api.github.com",
        );
    };
    match clock_skew_secs(&date, chrono::Utc::now()) {
        Some(skew) if skew.abs() <= 30 => {
            Check::new("Clock", Status::Ok, format!("within {}s", skew.abs()))
        }
        Some(skew) => Check::new(
            "Clock",
            Status::Fail,
            format!(
                "{}s off; desktops are refused beyond {}s",
                skew.abs(),
                rushdino_security::auth_hmac::MAX_CLOCK_SKEW_SECS
            ),
        )
        .fix("turn on time sync: sudo timedatectl set-ntp true"),
        None => Check::new(
            "Clock",
            Status::Skip,
            format!("unreadable Date header: {date}"),
        ),
    }
}

/// Seconds this machine's clock runs ahead of an HTTP `Date` header (negative when behind).
pub fn clock_skew_secs(http_date: &str, now: chrono::DateTime<chrono::Utc>) -> Option<i64> {
    let remote = chrono::DateTime::parse_from_rfc2822(http_date).ok()?;
    Some((now - remote.with_timezone(&chrono::Utc)).num_seconds())
}

/// Bot shells run under the OS guard that keeps the runtime home's secrets out of reach.
fn shell_guard() -> Check {
    #[cfg(target_os = "linux")]
    {
        let abi = rushdino_security::landlock_guard::kernel_abi();
        if rushdino_security::landlock_guard::available() {
            let note = if abi < 3 {
                " (before ABI 3 it cannot stop truncate(2) on private files)"
            } else {
                ""
            };
            return Check::new(
                "Shell guard",
                Status::Ok,
                format!("Landlock ABI {abi}{note}"),
            );
        }
        Check::new(
            "Shell guard",
            Status::Warn,
            format!("Landlock ABI {abi} cannot be applied here: bot shells run without the OS guard"),
        )
        .fix("use a kernel with Landlock 5.19 or newer, enabled at boot (lsm=…,landlock), and a container profile that allows it")
    }
    #[cfg(target_os = "macos")]
    {
        if std::path::Path::new(rushdino_security::confinement::SANDBOX_EXEC).is_file() {
            Check::new("Shell guard", Status::Ok, "Seatbelt")
        } else {
            Check::new("Shell guard", Status::Warn, "sandbox-exec is missing")
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    Check::new("Shell guard", Status::Skip, "no OS guard on this platform")
}

fn run_json(program: &str, args: &[&str]) -> Result<Value, String> {
    let output = Command::new(program)
        .args(args)
        .output()
        .map_err(|error| format!("`{program}` cannot run: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "`{program} {}` failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("unreadable `{program} {}`: {error}", args.join(" ")))
}

pub fn print(checks: &[Check]) {
    println!("\n{}", "Remote Access".bold());
    for check in checks {
        let icon = match check.status {
            Status::Ok => "✔".green(),
            Status::Warn => "⚠".yellow(),
            Status::Fail => "✖".red(),
            Status::Skip => "–".dimmed(),
        };
        println!("  {} {}: {}", icon, check.name.bold(), check.detail);
        if let Some(fix) = &check.fix {
            if check.status != Status::Ok {
                println!("      {}", format!("Fix: {fix}").yellow());
            }
        }
    }
}

#[cfg(test)]
#[path = "doctor_remote_tests.rs"]
mod tests;
