//! The per-task process Supervisor: a separate native helper that owns
//! confined execution domains. The server talks to it only through
//! [`protocol`]; a domain reaches its task only through [`channel`].
pub mod channel;
pub mod protocol;

#[cfg(any(
    target_os = "macos",
    all(target_os = "linux", feature = "test-backend")
))]
mod child;
#[cfg(any(
    target_os = "macos",
    all(target_os = "linux", feature = "test-backend")
))]
mod journal;
#[cfg(target_os = "macos")]
mod label;
#[cfg(all(target_os = "linux", feature = "test-backend"))]
#[path = "unconfined.rs"]
mod label;
#[cfg(any(
    target_os = "macos",
    all(target_os = "linux", feature = "test-backend")
))]
mod script;
#[cfg(any(
    target_os = "macos",
    all(target_os = "linux", feature = "test-backend")
))]
mod serve;

/// The confinement a serving Supervisor names in its hello reply.
pub const SEATBELT_LABEL: &str = "seatbelt_label";
/// The test-only backend: no OS confinement at all.
pub const UNCONFINED_TEST: &str = "unconfined_test";

/// The production helper: `rushdino-supervisor serve --home DIR --task ID
/// --idle-exit-secs N` serves one task under Seatbelt. `exec`, `script`,
/// `drain` and `check-policy` are internal modes the Supervisor runs
/// itself. Without Seatbelt there is no backend, whatever the features.
pub fn main(args: &[String]) -> i32 {
    #[cfg(target_os = "macos")]
    {
        dispatch(args, SEATBELT_LABEL)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = args;
        eprintln!("rushdino-supervisor: no confinement backend on this host");
        2
    }
}

/// The test-only helper (ADR 0062): the same Supervisor, journal, recovery
/// and script worker with no OS sandbox. It exists only in Linux builds with
/// the `test-backend` feature, which only dev-dependencies enable, and only
/// the `rushdino-supervisor-test` binary calls it.
#[cfg(all(target_os = "linux", feature = "test-backend"))]
pub mod test_backend {
    /// `describe-backend` prints the backend name; everything else is the
    /// production helper's interface.
    pub fn main(args: &[String]) -> i32 {
        if args.get(1).map(String::as_str) == Some("describe-backend") {
            println!("{}", super::UNCONFINED_TEST);
            return 0;
        }
        super::dispatch(args, super::UNCONFINED_TEST)
    }
}

#[cfg(any(
    target_os = "macos",
    all(target_os = "linux", feature = "test-backend")
))]
fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

#[cfg(any(
    target_os = "macos",
    all(target_os = "linux", feature = "test-backend")
))]
fn dispatch(args: &[String], backend: &'static str) -> i32 {
    match args.get(1).map(String::as_str) {
        Some("exec") => child::trampoline(&args[2..]),
        Some("script") => script::run(&args[2..]),
        Some("drain") => child::drain(&args[2..]),
        Some("check-policy") => args
            .get(2)
            .map_or(2, |path| child::check_policy(std::path::Path::new(path))),
        Some("serve") => {
            let (Some(home), Some(task)) = (flag(args, "--home"), flag(args, "--task")) else {
                eprintln!(
                    "usage: rushdino-supervisor serve --home DIR --task ID [--idle-exit-secs N]"
                );
                return 2;
            };
            let idle = flag(args, "--idle-exit-secs")
                .and_then(|s| s.parse().ok())
                .unwrap_or(60);
            serve::run(serve::Options {
                home: home.into(),
                task,
                idle: std::time::Duration::from_secs(idle),
                backend,
            })
        }
        _ => {
            eprintln!("usage: rushdino-supervisor serve --home DIR --task ID [--idle-exit-secs N]");
            2
        }
    }
}
