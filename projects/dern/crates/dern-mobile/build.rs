//! Links `dern-cue-bridge`'s Go bridge on Android.
//!
//! Go cannot build a static archive for Android, so `scripts/flutter.sh`
//! builds the bridge as a shared library, `libcue_bridge_android.so`, gives
//! `dern-cue-bridge` an empty archive in its place (through `CUE_BRIDGE_PATH`)
//! and points `DERN_CUE_BRIDGE_ANDROID` at the directory holding both. The app
//! ships the shared library next to this crate's.

use std::env;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-env-changed=DERN_CUE_BRIDGE_ANDROID");
    let target_os = env::var("CARGO_CFG_TARGET_OS");
    if target_os.as_deref() == Ok("ios") {
        println!("cargo:rustc-link-lib=resolv");
        return;
    }
    if target_os.as_deref() != Ok("android") {
        return;
    }
    let Ok(dir) = env::var("DERN_CUE_BRIDGE_ANDROID") else {
        panic!("DERN_CUE_BRIDGE_ANDROID is not set: build for Android with scripts/flutter.sh");
    };
    println!("cargo:rustc-link-search=native={dir}");
    println!("cargo:rustc-link-lib=dylib=cue_bridge_android");

    // `dern-cue-bridge` links `pthread`, which Android keeps in libc and some
    // NDKs have no archive for: give the linker an empty one.
    let out = PathBuf::from(env::var("OUT_DIR").expect("cargo sets OUT_DIR"));
    std::fs::write(out.join("libpthread.a"), b"!<arch>\n").expect("writing libpthread.a");
    println!("cargo:rustc-link-search=native={}", out.display());
}
