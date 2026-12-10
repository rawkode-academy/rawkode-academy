//! Build script for compiling the in-repo Go CUE bridge.
//!
//! Preserves the `CUE_BRIDGE_PATH` contract used by Nix sandboxed builds and
//! Android builds (`scripts/flutter.sh` + `crates/dern-mobile/build.rs`).

#![allow(clippy::panic, clippy::expect_used, clippy::too_many_lines)]

use std::collections::hash_map::DefaultHasher;
use std::env;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    if env::var("DOCS_RS").is_ok() {
        println!("cargo:warning=Skipping Go FFI build for docs.rs");
        return;
    }

    let manifest_dir =
        PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR not set"));

    for path in [
        "build.rs",
        "bridge.go",
        "bridge_test.go",
        "go.mod",
        "go.sum",
    ] {
        println!(
            "cargo:rerun-if-changed={}",
            manifest_dir.join(path).display()
        );
    }
    println!("cargo:rerun-if-env-changed=CUE_BRIDGE_PATH");

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR not set by cargo"));
    let target_triple = env::var("TARGET")
        .unwrap_or_else(|_| env::var("HOST").expect("Neither TARGET nor HOST set by cargo"));
    let is_windows = target_triple.contains("windows");

    let lib_filename = if is_windows {
        "libcue_bridge.lib"
    } else {
        "libcue_bridge.a"
    };

    let output_path = out_dir.join(lib_filename);
    let header_path = out_dir.join("libcue_bridge.h");

    let workspace_root = env::var("CARGO_WORKSPACE_DIR").map_or_else(
        |_| {
            manifest_dir
                .parent()
                .and_then(|p| p.parent())
                .expect("Failed to derive workspace root from manifest directory")
                .to_path_buf()
        },
        PathBuf::from,
    );

    let source_fingerprint = bridge_source_fingerprint(&manifest_dir);
    let fingerprint_path = out_dir.join("libcue_bridge.fingerprint");
    let sources_changed = bridge_sources_changed(&fingerprint_path, &source_fingerprint);

    let used_override = try_use_env_prebuilt(lib_filename, &output_path, &header_path);
    if !used_override
        && (sources_changed
            || !try_use_prebuilt(
                lib_filename,
                &manifest_dir,
                &workspace_root,
                &output_path,
                &header_path,
            ))
    {
        build_go_bridge(&manifest_dir, &output_path, &target_triple);
        assert!(
            output_path.exists(),
            "Go bridge library was not created at expected path: {}",
            output_path.display()
        );
    }

    write_bridge_fingerprint(&fingerprint_path, &source_fingerprint);
    configure_rustc_linking(&target_triple, &out_dir);
}

fn bridge_source_fingerprint(bridge_dir: &Path) -> String {
    let mut hasher = DefaultHasher::new();
    for path in tracked_go_paths(bridge_dir) {
        path.hash(&mut hasher);
        if let Ok(bytes) = fs::read(&path) {
            bytes.hash(&mut hasher);
        }
    }
    format!("{:016x}", hasher.finish())
}

fn bridge_sources_changed(fingerprint_path: &Path, source_fingerprint: &str) -> bool {
    fs::read_to_string(fingerprint_path).is_ok_and(|existing| existing != source_fingerprint)
}

fn write_bridge_fingerprint(fingerprint_path: &Path, source_fingerprint: &str) {
    fs::write(fingerprint_path, source_fingerprint)
        .unwrap_or_else(|e| panic!("Failed to write bridge fingerprint: {e}"));
}

fn tracked_go_paths(bridge_dir: &Path) -> [PathBuf; 4] {
    [
        bridge_dir.join("bridge.go"),
        bridge_dir.join("bridge_test.go"),
        bridge_dir.join("go.mod"),
        bridge_dir.join("go.sum"),
    ]
}

fn copy_prebuilt(
    lib_path: &Path,
    header_path_candidate: &Path,
    output_path: &Path,
    header_path: &Path,
) {
    let _ = fs::remove_file(output_path);
    let _ = fs::remove_file(header_path);
    fs::copy(lib_path, output_path).unwrap_or_else(|e| {
        panic!(
            "Failed to copy pre-built bridge from {}: {e}",
            lib_path.display()
        )
    });
    fs::copy(header_path_candidate, header_path).unwrap_or_else(|e| {
        panic!(
            "Failed to copy pre-built header from {}: {e}",
            header_path_candidate.display()
        )
    });
}

fn try_use_env_prebuilt(lib_filename: &str, output_path: &Path, header_path: &Path) -> bool {
    let Ok(base) = env::var("CUE_BRIDGE_PATH") else {
        return false;
    };
    if base.is_empty() {
        return false;
    }
    let base = PathBuf::from(base);
    for profile in ["release", "debug"] {
        let lib_path = base.join(profile).join(lib_filename);
        let hdr_path = base.join(profile).join("libcue_bridge.h");
        if lib_path.is_file() && hdr_path.is_file() {
            copy_prebuilt(&lib_path, &hdr_path, output_path, header_path);
            return true;
        }
    }
    false
}

fn try_use_prebuilt(
    lib_filename: &str,
    bridge_dir: &Path,
    workspace_root: &Path,
    output_path: &Path,
    header_path: &Path,
) -> bool {
    let newest_source_time = tracked_go_paths(bridge_dir)
        .iter()
        .filter_map(|p| p.metadata().ok())
        .filter_map(|m| m.modified().ok())
        .max();

    let prebuilt_locations = [
        (
            workspace_root.join("target/release").join(lib_filename),
            workspace_root.join("target/release/libcue_bridge.h"),
        ),
        (
            workspace_root.join("target/debug").join(lib_filename),
            workspace_root.join("target/debug/libcue_bridge.h"),
        ),
        (
            bridge_dir.join("target/release").join(lib_filename),
            bridge_dir.join("target/release/libcue_bridge.h"),
        ),
        (
            bridge_dir.join("target/debug").join(lib_filename),
            bridge_dir.join("target/debug/libcue_bridge.h"),
        ),
    ];

    for (lib_path, header_path_candidate) in &prebuilt_locations {
        if lib_path.is_file() && header_path_candidate.is_file() {
            if let Some(source_time) = newest_source_time
                && let Ok(lib_meta) = lib_path.metadata()
                && let Ok(lib_time) = lib_meta.modified()
                && lib_time < source_time
            {
                continue;
            }
            copy_prebuilt(lib_path, header_path_candidate, output_path, header_path);
            return true;
        }
    }
    false
}

fn build_go_bridge(bridge_dir: &Path, output_path: &Path, target_triple: &str) {
    let mut cmd = Command::new("go");
    cmd.current_dir(bridge_dir).arg("build");
    cmd.env("CGO_ENABLED", "1");

    if let Some(go_os) = go_os_from_target(target_triple) {
        cmd.env("GOOS", go_os);
    }
    if let Some(go_arch) = go_arch_from_target(target_triple) {
        cmd.env("GOARCH", go_arch);
    }

    if target_triple.contains("linux") {
        let host_triple = env::var("HOST").unwrap_or_else(|_| target_triple.to_string());
        if host_triple != target_triple {
            if Command::new("zig").arg("version").output().is_ok() {
                let zig_arch = if target_triple.starts_with("x86_64") {
                    "x86_64"
                } else if target_triple.starts_with("aarch64") {
                    "aarch64"
                } else {
                    panic!("Unsupported cross-compilation architecture: {target_triple}");
                };
                let zig_target = format!("{zig_arch}-linux-gnu");
                cmd.env("CC", format!("zig cc -target {zig_target}"));
                cmd.env("CXX", format!("zig c++ -target {zig_target}"));
                cmd.env("AR", "zig ar");
            } else {
                panic!(
                    "Cross-compiling from {host_triple} to {target_triple} requires Zig or CUE_BRIDGE_PATH."
                );
            }
        }
    }

    #[cfg(target_os = "macos")]
    {
        cmd.env("MACOSX_DEPLOYMENT_TARGET", "11.0");
        cmd.env("CGO_CFLAGS", "-mmacosx-version-min=11.0");
        cmd.env("CGO_LDFLAGS", "-mmacosx-version-min=11.0");
    }

    if bridge_dir.join("vendor").exists() {
        cmd.arg("-mod=vendor");
    }

    let output_str = output_path
        .to_str()
        .expect("Failed to convert output path to string");
    cmd.args(["-buildmode=c-archive", "-o", output_str, "bridge.go"]);

    let output = cmd
        .output()
        .expect("Failed to execute Go command. Make sure Go is installed.");
    assert!(
        output.status.success(),
        "Failed to build Go bridge:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn go_os_from_target(target_triple: &str) -> Option<&'static str> {
    if target_triple.contains("darwin") {
        Some("darwin")
    } else if target_triple.contains("linux") {
        Some("linux")
    } else if target_triple.contains("windows") {
        Some("windows")
    } else {
        None
    }
}

fn go_arch_from_target(target_triple: &str) -> Option<&'static str> {
    if target_triple.starts_with("aarch64") {
        Some("arm64")
    } else if target_triple.starts_with("x86_64") {
        Some("amd64")
    } else {
        None
    }
}

fn configure_rustc_linking(target_triple: &str, out_dir: &Path) {
    println!("cargo:rustc-link-search=native={}", out_dir.display());
    println!("cargo:rustc-link-lib=static=cue_bridge");

    if target_triple.contains("windows") {
        println!("cargo:rustc-link-lib=ws2_32");
        println!("cargo:rustc-link-lib=userenv");
        println!("cargo:rustc-link-lib=ntdll");
        println!("cargo:rustc-link-lib=winmm");
        println!("cargo:rustc-link-lib=legacy_stdio_definitions");
    } else {
        println!("cargo:rustc-link-lib=pthread");
        println!("cargo:rustc-link-lib=m");
        println!("cargo:rustc-link-lib=dl");

        if target_triple.contains("apple") || target_triple.contains("darwin") {
            println!("cargo:rustc-link-lib=framework=Security");
            println!("cargo:rustc-link-lib=framework=CoreFoundation");
            println!("cargo:rustc-link-lib=framework=SystemConfiguration");
        }
    }
}
