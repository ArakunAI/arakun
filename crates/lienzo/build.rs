//! Tells the linker where Homebrew keeps libjpeg-turbo on macOS.
//!
//! The `turbojpeg` feature links the system library by name. On Linux it is in a
//! folder the linker searches; Homebrew's is not, so `cargo test -p lienzo` failed
//! with "library 'turbojpeg' not found". Only that library's own folder is added, so
//! nothing else starts to link against Homebrew.

use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=HOMEBREW_PREFIX");
    let macos = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos");
    if !macos || std::env::var_os("CARGO_FEATURE_TURBOJPEG").is_none() {
        return;
    }
    // Apple silicon, then Intel; HOMEBREW_PREFIX covers an install somewhere else.
    let prefixes = std::env::var_os("HOMEBREW_PREFIX")
        .map(PathBuf::from)
        .into_iter()
        .chain(["/opt/homebrew", "/usr/local"].map(PathBuf::from));
    for prefix in prefixes {
        let lib = prefix.join("opt/jpeg-turbo/lib");
        if lib.join("libturbojpeg.dylib").exists() {
            println!("cargo:rustc-link-search=native={}", lib.display());
            return;
        }
    }
    println!(
        "cargo:warning=libjpeg-turbo was not found: run tools/setup-dev.sh, or brew install jpeg-turbo"
    );
}
