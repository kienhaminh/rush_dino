//! The `rushdino-supervisor` helper binary; see [`rushdino_supervisor::main`].
fn main() {
    let args: Vec<String> = std::env::args().collect();
    std::process::exit(rushdino_supervisor::main(&args));
}
