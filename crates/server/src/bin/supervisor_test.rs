//! `rushdino-supervisor-test`: the unconfined Supervisor integration tests
//! use on Linux (ADR 0062). It is built only with the `test-backend`
//! feature, which only dev-dependencies enable.
fn main() {
    #[cfg(target_os = "linux")]
    {
        let args: Vec<String> = std::env::args().collect();
        std::process::exit(rushdino_supervisor::test_backend::main(&args));
    }
    #[cfg(not(target_os = "linux"))]
    {
        eprintln!("rushdino-supervisor-test: the test backend is Linux-only");
        std::process::exit(2);
    }
}
