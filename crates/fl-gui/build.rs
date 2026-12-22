//! Links packaging/fl-modman.res (the app icon) into fl-modman-gui.exe on windows-msvc.

fn main() {
    let res = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap())
        .join("../../packaging/fl-modman.res");
    println!("cargo:rerun-if-changed={}", res.display());
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if os == "windows" && env == "msvc" {
        println!("cargo:rustc-link-arg-bins={}", res.display());
    }
}
