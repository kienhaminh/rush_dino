//! `rushdino-supervisor serve --home DIR --task ID --idle-exit-secs N`
//! serves one task. `exec`, `script`, `drain` and `check-policy` are
//! internal modes the Supervisor runs itself.
#[cfg(target_os = "macos")]
mod child;
#[cfg(target_os = "macos")]
mod journal;
#[cfg(target_os = "macos")]
mod label;
#[cfg(target_os = "macos")]
mod script;
#[cfg(target_os = "macos")]
mod serve;

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

#[cfg(target_os = "macos")]
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let code = match args.get(1).map(String::as_str) {
        Some("exec") => child::trampoline(&args[2..]),
        Some("script") => script::run(&args[2..]),
        Some("drain") => child::drain(&args[2..]),
        Some("check-policy") => args
            .get(2)
            .map_or(2, |path| child::check_policy(std::path::Path::new(path))),
        Some("serve") => {
            let (Some(home), Some(task)) = (flag(&args, "--home"), flag(&args, "--task")) else {
                eprintln!(
                    "usage: rushdino-supervisor serve --home DIR --task ID [--idle-exit-secs N]"
                );
                std::process::exit(2);
            };
            let idle = flag(&args, "--idle-exit-secs")
                .and_then(|s| s.parse().ok())
                .unwrap_or(60);
            serve::run(serve::Options {
                home: home.into(),
                task,
                idle: std::time::Duration::from_secs(idle),
            })
        }
        _ => {
            eprintln!("usage: rushdino-supervisor serve --home DIR --task ID [--idle-exit-secs N]");
            2
        }
    };
    std::process::exit(code);
}

#[cfg(not(target_os = "macos"))]
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let _ = flag(&args, "--home");
    eprintln!("rushdino-supervisor: no confinement backend on this host");
    std::process::exit(2);
}
