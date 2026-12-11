// Tells the client which exact target it was built for. `std::env::consts::ARCH`
// says "arm" for both ARMv6 and ARMv7, but an ARMv7 binary crashes on an ARMv6
// Pi Zero, so self-update needs the precise target (external audit PORT-2).
fn main() {
    let target = std::env::var("TARGET").unwrap_or_default();
    println!("cargo:rustc-env=TAPKVM_BUILD_TARGET={target}");
    println!("cargo:rerun-if-changed=build.rs");
}
