fn main() {
    println!("cargo:rerun-if-changed=migrations");
    println!("cargo:rerun-if-changed=migrations_legacy");
    println!("cargo:rerun-if-changed=migrations_legacy_2026_11");
}
