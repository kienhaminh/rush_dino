// This no-op script enables build dependencies. Track only its own source so a
// fresh Git checkout doesn't invalidate every dependent via package mtimes.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
}
