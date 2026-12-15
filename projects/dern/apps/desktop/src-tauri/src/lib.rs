//! `dern-desktop`: the Tauri v2 desktop application for Dern.
//!
//! The backend lives in `dern-desktop-core`; this crate only wraps its
//! dispatchers in Tauri commands and forwards its events to the `WebView`.

pub mod commands;
pub mod qr;

pub use dern_desktop_core::{backend, build_app_state, default_dern_home, state};

#[cfg(feature = "tauri-desktop")]
use std::sync::Arc;

/// Launches the native Tauri v2 desktop window when compiled with
/// `--features tauri-desktop`.
#[cfg(feature = "tauri-desktop")]
pub fn run_tauri_app() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let state = build_app_state(default_dern_home());
    let backend_for_events = Arc::clone(&state.backend);
    let backend_for_exit = Arc::clone(&state.backend);

    tauri::Builder::default()
        .manage(state)
        .setup(move |app| {
            connect_backend(app, &backend_for_events);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::tauri_commands::status,
            commands::tauri_commands::unlock,
            commands::tauri_commands::lock_now,
            commands::tauri_commands::touch_activity,
            commands::tauri_commands::check_auto_lock,
            commands::tauri_commands::switch_profile,
            commands::tauri_commands::list_vaults,
            commands::tauri_commands::create_vault,
            commands::tauri_commands::join_vault,
            commands::tauri_commands::list_items,
            commands::tauri_commands::search_spotlight,
            commands::tauri_commands::get_item,
            commands::tauri_commands::reveal_field,
            commands::tauri_commands::copy_field,
            commands::tauri_commands::get_totp,
            commands::tauri_commands::put_item,
            commands::tauri_commands::trash_item,
            commands::tauri_commands::restore_trashed_item,
            commands::tauri_commands::purge_trashed_item,
            commands::tauri_commands::set_favorite,
            commands::tauri_commands::set_archived,
            commands::tauri_commands::item_history,
            commands::tauri_commands::restore_version,
            commands::tauri_commands::list_conflicts,
            commands::tauri_commands::resolve_conflict,
            commands::tauri_commands::upload_attachment,
            commands::tauri_commands::download_attachment,
            commands::tauri_commands::delete_attachment,
            commands::tauri_commands::generate_password,
            commands::tauri_commands::copy_generated_password,
            commands::tauri_commands::clipboard_status,
            commands::tauri_commands::wipe_clipboard,
            commands::tauri_commands::list_core_types,
            commands::tauri_commands::get_cue_config,
            commands::tauri_commands::pull_cue_config,
            commands::tauri_commands::preview_cue_config,
            commands::tauri_commands::push_cue_config,
            commands::tauri_commands::get_device_tree,
            commands::tauri_commands::revoke_device,
            commands::tauri_commands::start_pairing_sponsor,
            commands::tauri_commands::start_pairing_joiner,
            commands::tauri_commands::pairing_status,
            commands::tauri_commands::respond_pairing,
            commands::tauri_commands::list_members,
            commands::tauri_commands::check_account,
            commands::tauri_commands::confirm_account,
            commands::tauri_commands::share_vault,
            commands::tauri_commands::unshare_vault,
            commands::tauri_commands::sweep_vault,
            commands::tauri_commands::rotate_vault,
            commands::tauri_commands::list_approvals,
            commands::tauri_commands::resolve_approval,
            commands::tauri_commands::validate_url,
            commands::tauri_commands::run_watchtower,
            commands::tauri_commands::dismiss_watchtower_alert,
            commands::tauri_commands::generate_secret,
            commands::tauri_commands::measure_secret_strength,
            commands::tauri_commands::list_generator_history,
            commands::tauri_commands::reveal_generator_history_entry,
            commands::tauri_commands::copy_generator_history_entry,
            commands::tauri_commands::copy_generated_secret,
            commands::tauri_commands::clear_generator_history,
            commands::tauri_commands::preview_import,
            commands::tauri_commands::commit_import,
            commands::tauri_commands::cancel_import,
            commands::tauri_commands::inspect_dern_backup,
            commands::tauri_commands::export_dern_backup,
            commands::tauri_commands::restore_dern_backup,
            commands::tauri_commands::start_oauth_sign_in,
            commands::tauri_commands::sign_in_status,
            commands::tauri_commands::submit_oauth_callback,
            commands::tauri_commands::cancel_oauth_sign_in,
            commands::tauri_commands::open_external_url,
            commands::tauri_commands::open_saved_files_folder,
            commands::tauri_commands::onboarding_init_passkey,
            commands::tauri_commands::onboarding_recover,
            commands::tauri_commands::onboarding_start_pairing,
        ])
        .build(tauri::generate_context!())?
        .run(move |_app, event| {
            // Quitting locks for good: the session is zeroised and the
            // clipboard wiped before the process goes.
            if let tauri::RunEvent::Exit = event {
                tauri::async_runtime::block_on(async {
                    let _ = backend_for_exit.quit().await;
                });
            }
        });
    Ok(())
}

/// Forwards the backend's approval and lock events to the `WebView` and
/// starts the session timer and the OS lock watcher. They run for the life
/// of the app, held in its managed state, so the session locks at its
/// deadline and on an OS lock or sleep even when the `WebView` is idle.
#[cfg(feature = "tauri-desktop")]
fn connect_backend(app: &tauri::App, backend: &Arc<backend::DesktopBackend>) {
    use tauri::{Emitter as _, Manager as _};

    let handle_auth = app.handle().clone();
    backend.approvals().set_notifier(Arc::new(move |req| {
        let _ = handle_auth.emit("dern://approval-requested", req);
    }));
    let handle_lock = app.handle().clone();
    backend.set_lock_notifier(Arc::new(move |reason| {
        let _ = handle_lock.emit("dern://locked", reason);
    }));
    let tasks = tauri::async_runtime::block_on(async { backend.start_session_tasks() });
    app.manage(tasks);
}
