// The exact target this server was built for, written into each backup's
// manifest (D107) so a restore can say where a backup came from.
fn main() {
    let target = std::env::var("TARGET").unwrap_or_default();
    println!("cargo:rustc-env=TAPKVM_BUILD_TARGET={target}");
    println!("cargo:rerun-if-changed=build.rs");
}
