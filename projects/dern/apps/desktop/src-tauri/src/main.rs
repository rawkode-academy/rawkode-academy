//! Binary entrypoint for `dern-desktop`.

#[cfg(feature = "tauri-desktop")]
fn main() {
    if let Err(err) = dern_desktop_lib::run_tauri_app() {
        eprintln!("dern-desktop error: {err}");
        std::process::exit(1);
    }
}

#[cfg(not(feature = "tauri-desktop"))]
fn main() {
    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("failed to start tokio runtime: {e}");
            std::process::exit(1);
        }
    };
    rt.block_on(async {
        let state = dern_desktop_lib::build_app_state(dern_desktop_lib::default_dern_home());
        match dern_desktop_core::commands::dispatch_status(&state.backend).await {
            Ok(status) => {
                println!(
                    "dern-desktop pure-Rust backend ready (home={}, keyring_exists={}, profiles={})",
                    status.socket_path, status.keyring_exists, status.profile_count
                );
                println!("Rebuild with `--features tauri-desktop` on a GUI host to launch the WebView.");
            }
            Err(e) => {
                eprintln!("dern-desktop status error: {e}");
                std::process::exit(1);
            }
        }
    });
}
