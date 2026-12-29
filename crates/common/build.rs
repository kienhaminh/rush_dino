fn main() {
    println!("cargo:rerun-if-changed=upgrade_0110");
    println!("cargo:rerun-if-changed=migrations");
}
