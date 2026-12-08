//! Build script for `dern-desktop`. Runs `tauri-build` only when the
//! `tauri-desktop` feature is enabled so pure-Rust headless tests build
//! without GTK or `WebKitGTK` system headers.

fn main() {
    #[cfg(feature = "tauri-desktop")]
    tauri_build::build();
}
