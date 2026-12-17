//! Tauri v2 `#[tauri::command]` IPC handlers. Each one delegates to a
//! dispatcher in `dern_desktop_core::commands`; no logic lives here.

#[cfg(feature = "tauri-desktop")]
pub mod tauri_commands {
    //! Native Tauri v2 `#[tauri::command]` bindings delegating directly to
    //! the pure-Rust dispatchers.

    // Each wrapper is documented by the dispatcher it calls, takes the owned
    // values Tauri deserialises and returns whatever the WebView asked for,
    // and the dispatchers are meant to be taken whole.
    #![allow(
        missing_docs,
        clippy::needless_pass_by_value,
        clippy::must_use_candidate,
        clippy::wildcard_imports
    )]

    use std::collections::BTreeMap;

    use dern_core::schema::ConfigModule;
    use dern_desktop_core::backend::{RootAuthInput, SampleCueItemInput};
    use dern_desktop_core::commands::*;
    use dern_desktop_core::state::*;
    use tauri::State;

    use crate::qr::PairingSessionView;

    #[tauri::command]
    pub async fn status(
        state: State<'_, AppState>,
    ) -> std::result::Result<DesktopStatusDto, String> {
        dispatch_status(&state.backend).await
    }

    #[tauri::command]
    pub async fn unlock(
        state: State<'_, AppState>,
        input: UnlockInput,
        profile_did: Option<String>,
        idle_ttl_secs: Option<u64>,
    ) -> std::result::Result<DesktopStatusDto, String> {
        dispatch_unlock(&state.backend, input, profile_did, idle_ttl_secs).await
    }

    #[tauri::command]
    pub async fn lock_now(
        state: State<'_, AppState>,
        reason: Option<LockReasonDto>,
    ) -> std::result::Result<DesktopStatusDto, String> {
        dispatch_lock_now(&state.backend, reason).await
    }

    #[tauri::command]
    pub async fn touch_activity(
        state: State<'_, AppState>,
    ) -> std::result::Result<DesktopStatusDto, String> {
        dispatch_touch_activity(&state.backend).await
    }

    #[tauri::command]
    pub async fn check_auto_lock(
        state: State<'_, AppState>,
    ) -> std::result::Result<Option<LockReasonDto>, String> {
        dispatch_check_auto_lock(&state.backend).await
    }

    #[tauri::command]
    pub async fn switch_profile(
        state: State<'_, AppState>,
        did: String,
    ) -> std::result::Result<DesktopStatusDto, String> {
        dispatch_switch_profile(&state.backend, did).await
    }

    #[tauri::command]
    pub async fn list_vaults(
        state: State<'_, AppState>,
    ) -> std::result::Result<Vec<VaultSummaryDto>, String> {
        dispatch_list_vaults(&state.backend).await
    }

    #[tauri::command]
    pub async fn create_vault(
        state: State<'_, AppState>,
        name: String,
        personal: bool,
    ) -> std::result::Result<VaultSummaryDto, String> {
        dispatch_create_vault(&state.backend, name, personal).await
    }

    #[tauri::command]
    pub async fn join_vault(
        state: State<'_, AppState>,
        link_or_ref: String,
        fingerprint: Option<String>,
    ) -> std::result::Result<VaultSummaryDto, String> {
        dispatch_join_vault(&state.backend, link_or_ref, fingerprint).await
    }

    #[tauri::command]
    pub async fn list_items(
        state: State<'_, AppState>,
        vault: Option<String>,
        include_archived: bool,
        include_trashed: bool,
    ) -> std::result::Result<Vec<ItemSummaryDto>, String> {
        dispatch_list_items(&state.backend, vault, include_archived, include_trashed).await
    }

    #[tauri::command]
    pub async fn search_spotlight(
        state: State<'_, AppState>,
        query: String,
        limit: Option<usize>,
    ) -> std::result::Result<Vec<ItemSummaryDto>, String> {
        dispatch_search_spotlight(&state.backend, query, limit).await
    }

    #[tauri::command]
    pub async fn get_item(
        state: State<'_, AppState>,
        vault: String,
        name_or_id: String,
    ) -> std::result::Result<ItemDetailDto, String> {
        dispatch_get_item(&state.backend, vault, name_or_id).await
    }

    #[tauri::command]
    pub async fn reveal_field(
        state: State<'_, AppState>,
        vault: String,
        item_id: String,
        scope: String,
        key: String,
    ) -> std::result::Result<RevealedFieldDto, String> {
        dispatch_reveal_field(&state.backend, vault, item_id, scope, key).await
    }

    #[tauri::command]
    pub async fn copy_field(
        state: State<'_, AppState>,
        vault: String,
        item_id: String,
        scope: String,
        key: String,
    ) -> std::result::Result<ClipboardStatusDto, String> {
        dispatch_copy_field(&state.backend, vault, item_id, scope, key).await
    }

    #[tauri::command]
    pub async fn get_totp(
        state: State<'_, AppState>,
        vault: String,
        name_or_id: String,
    ) -> std::result::Result<TotpDto, String> {
        dispatch_get_totp(&state.backend, vault, name_or_id).await
    }

    #[tauri::command]
    pub async fn put_item(
        state: State<'_, AppState>,
        input: PutItemInput,
    ) -> std::result::Result<ItemDetailDto, String> {
        dispatch_put_item(&state.backend, input).await
    }

    #[tauri::command]
    pub async fn trash_item(
        state: State<'_, AppState>,
        vault: String,
        name_or_id: String,
    ) -> std::result::Result<(), String> {
        dispatch_trash_item(&state.backend, vault, name_or_id).await
    }

    #[tauri::command]
    pub async fn restore_trashed_item(
        state: State<'_, AppState>,
        vault: String,
        name_or_id: String,
    ) -> std::result::Result<ItemDetailDto, String> {
        dispatch_restore_trashed_item(&state.backend, vault, name_or_id).await
    }

    #[tauri::command]
    pub async fn purge_trashed_item(
        state: State<'_, AppState>,
        vault: String,
        name_or_id: String,
    ) -> std::result::Result<(), String> {
        dispatch_purge_trashed_item(&state.backend, vault, name_or_id).await
    }

    #[tauri::command]
    pub async fn set_favorite(
        state: State<'_, AppState>,
        vault: String,
        name_or_id: String,
        favorite: bool,
    ) -> std::result::Result<ItemDetailDto, String> {
        dispatch_set_favorite(&state.backend, vault, name_or_id, favorite).await
    }

    #[tauri::command]
    pub async fn set_archived(
        state: State<'_, AppState>,
        vault: String,
        name_or_id: String,
        archived: bool,
    ) -> std::result::Result<ItemDetailDto, String> {
        dispatch_set_archived(&state.backend, vault, name_or_id, archived).await
    }

    #[tauri::command]
    pub async fn item_history(
        state: State<'_, AppState>,
        vault: String,
        name_or_id: String,
    ) -> std::result::Result<Vec<ItemVersionDto>, String> {
        dispatch_item_history(&state.backend, vault, name_or_id).await
    }

    #[tauri::command]
    pub async fn restore_version(
        state: State<'_, AppState>,
        vault: String,
        name_or_id: String,
        version: u64,
    ) -> std::result::Result<ItemDetailDto, String> {
        dispatch_restore_version(&state.backend, vault, name_or_id, version).await
    }

    #[tauri::command]
    pub async fn list_conflicts(
        state: State<'_, AppState>,
        vault: String,
    ) -> std::result::Result<Vec<ItemConflictDto>, String> {
        dispatch_list_conflicts(&state.backend, vault).await
    }

    #[tauri::command]
    pub async fn resolve_conflict(
        state: State<'_, AppState>,
        vault: String,
        item_id: String,
        branch_digest_hex: String,
    ) -> std::result::Result<ItemDetailDto, String> {
        dispatch_resolve_conflict(&state.backend, vault, item_id, branch_digest_hex).await
    }

    #[tauri::command]
    pub async fn upload_attachment(
        state: State<'_, AppState>,
        vault: String,
        item_name_or_id: String,
        filename: String,
        mime_type: String,
        data_b64: String,
    ) -> std::result::Result<AttachmentMetaDto, String> {
        dispatch_upload_attachment(
            &state.backend,
            vault,
            item_name_or_id,
            filename,
            mime_type,
            data_b64,
        )
        .await
    }

    #[tauri::command]
    pub async fn download_attachment(
        state: State<'_, AppState>,
        vault: String,
        item_name_or_id: String,
        blob_id: String,
    ) -> std::result::Result<SavedAttachmentDto, String> {
        dispatch_download_attachment(&state.backend, vault, item_name_or_id, blob_id).await
    }

    #[tauri::command]
    pub async fn delete_attachment(
        state: State<'_, AppState>,
        vault: String,
        item_name_or_id: String,
        blob_id: String,
    ) -> std::result::Result<ItemDetailDto, String> {
        dispatch_delete_attachment(&state.backend, vault, item_name_or_id, blob_id).await
    }

    #[tauri::command]
    pub fn generate_password(state: State<'_, AppState>, length: u32, symbols: bool) -> String {
        dispatch_generate_password(&state.backend, length, symbols)
    }

    #[tauri::command]
    pub fn copy_generated_password(
        state: State<'_, AppState>,
        password: String,
    ) -> std::result::Result<ClipboardStatusDto, String> {
        dispatch_copy_generated_password(&state.backend, &password)
    }

    #[tauri::command]
    pub fn clipboard_status(state: State<'_, AppState>) -> ClipboardStatusDto {
        dispatch_clipboard_status(&state.backend)
    }

    #[tauri::command]
    pub fn wipe_clipboard(
        state: State<'_, AppState>,
    ) -> std::result::Result<ClipboardStatusDto, String> {
        dispatch_wipe_clipboard(&state.backend)
    }

    #[tauri::command]
    pub fn list_core_types(state: State<'_, AppState>) -> Vec<ItemTypeSpecDto> {
        dispatch_list_core_types(&state.backend)
    }

    #[tauri::command]
    pub async fn get_cue_config(
        state: State<'_, AppState>,
        vault: String,
    ) -> std::result::Result<VaultConfigDto, String> {
        dispatch_get_cue_config(&state.backend, vault).await
    }

    #[tauri::command]
    pub async fn pull_cue_config(
        state: State<'_, AppState>,
        vault: String,
    ) -> std::result::Result<VaultConfigDto, String> {
        dispatch_pull_cue_config(&state.backend, vault).await
    }

    #[tauri::command]
    pub async fn preview_cue_config(
        state: State<'_, AppState>,
        vault: String,
        files: BTreeMap<String, String>,
        sample_item: Option<SampleCueItemInput>,
    ) -> std::result::Result<CueEvalPreviewDto, String> {
        dispatch_preview_cue_config(&state.backend, vault, files, sample_item).await
    }

    #[tauri::command]
    pub async fn push_cue_config(
        state: State<'_, AppState>,
        vault: String,
        files: ConfigModule,
        base_version: Option<u64>,
    ) -> std::result::Result<VaultConfigDto, String> {
        dispatch_push_cue_config(&state.backend, vault, files, base_version).await
    }

    #[tauri::command]
    pub async fn get_device_tree(
        state: State<'_, AppState>,
    ) -> std::result::Result<DeviceTreeDto, String> {
        dispatch_get_device_tree(&state.backend).await
    }

    #[tauri::command]
    pub async fn revoke_device(
        state: State<'_, AppState>,
        device_id: String,
        auth: Option<RootAuthInput>,
    ) -> std::result::Result<Vec<String>, String> {
        dispatch_revoke_device(&state.backend, device_id, auth).await
    }

    #[tauri::command]
    pub async fn start_pairing_sponsor(
        state: State<'_, AppState>,
        ticket: Option<String>,
        root_auth: Option<RootAuthInput>,
        reauth: Option<ReauthInput>,
    ) -> std::result::Result<PairingSessionView, String> {
        dispatch_start_pairing_sponsor(&state.backend, ticket, root_auth, reauth)
            .await
            .map(PairingSessionView::from)
    }

    #[tauri::command]
    pub async fn start_pairing_joiner(
        state: State<'_, AppState>,
        device_name: String,
        kind: String,
        ticket: Option<String>,
    ) -> std::result::Result<PairingSessionView, String> {
        dispatch_start_pairing_joiner(&state.backend, device_name, kind, ticket)
            .await
            .map(PairingSessionView::from)
    }

    #[tauri::command]
    pub async fn pairing_status(
        state: State<'_, AppState>,
        session_id: String,
    ) -> std::result::Result<PairingSessionView, String> {
        dispatch_pairing_status(&state.backend, session_id)
            .await
            .map(PairingSessionView::from)
    }

    #[tauri::command]
    pub async fn respond_pairing(
        state: State<'_, AppState>,
        session_id: String,
        approved: bool,
    ) -> std::result::Result<PairingSessionView, String> {
        dispatch_respond_pairing(&state.backend, session_id, approved)
            .await
            .map(PairingSessionView::from)
    }

    #[tauri::command]
    pub async fn list_members(
        state: State<'_, AppState>,
        vault: String,
    ) -> std::result::Result<Vec<MemberDto>, String> {
        dispatch_list_members(&state.backend, vault).await
    }

    #[tauri::command]
    pub async fn check_account(
        state: State<'_, AppState>,
        handle_or_did: String,
    ) -> std::result::Result<AccountCheckDto, String> {
        dispatch_check_account(&state.backend, handle_or_did).await
    }

    #[tauri::command]
    pub async fn confirm_account(
        state: State<'_, AppState>,
        did: String,
        fingerprint: String,
        reauth: ReauthInput,
    ) -> std::result::Result<AccountCheckDto, String> {
        dispatch_confirm_account(&state.backend, did, fingerprint, reauth).await
    }

    #[tauri::command]
    pub async fn share_vault(
        state: State<'_, AppState>,
        vault: String,
        did: String,
        role: String,
        ttl_secs: Option<u64>,
        reauth: Option<ReauthInput>,
    ) -> std::result::Result<String, String> {
        dispatch_share_vault(&state.backend, vault, did, role, ttl_secs, reauth).await
    }

    #[tauri::command]
    pub async fn unshare_vault(
        state: State<'_, AppState>,
        vault: String,
        did: String,
    ) -> std::result::Result<u64, String> {
        dispatch_unshare_vault(&state.backend, vault, did).await
    }

    #[tauri::command]
    pub async fn sweep_vault(
        state: State<'_, AppState>,
        vault: String,
    ) -> std::result::Result<Vec<String>, String> {
        dispatch_sweep_vault(&state.backend, vault).await
    }

    #[tauri::command]
    pub async fn rotate_vault(
        state: State<'_, AppState>,
        vault: String,
    ) -> std::result::Result<u64, String> {
        dispatch_rotate_vault(&state.backend, vault).await
    }

    #[tauri::command]
    pub fn list_approvals(state: State<'_, AppState>) -> Vec<ApprovalRequestDto> {
        dispatch_list_approvals(&state.backend)
    }

    #[tauri::command]
    pub async fn resolve_approval(
        state: State<'_, AppState>,
        id: String,
        approved: bool,
        confirm_code: Option<String>,
    ) -> std::result::Result<ApprovalRequestDto, String> {
        dispatch_resolve_approval(&state.backend, id, approved, confirm_code).await
    }

    #[tauri::command]
    pub fn validate_url(url: String) -> std::result::Result<String, String> {
        validate_launch_url(&url)
    }

    #[tauri::command]
    pub async fn run_watchtower(
        state: State<'_, AppState>,
        check_breaches: bool,
        include_archived: bool,
    ) -> std::result::Result<WatchtowerReportDto, String> {
        dispatch_run_watchtower(&state.backend, check_breaches, include_archived).await
    }

    #[tauri::command]
    pub async fn dismiss_watchtower_alert(
        state: State<'_, AppState>,
        dismissal_id: String,
        dismiss: bool,
    ) -> std::result::Result<(), String> {
        dispatch_dismiss_watchtower_alert(&state.backend, dismissal_id, dismiss).await
    }

    #[tauri::command]
    pub async fn generate_secret(
        state: State<'_, AppState>,
        request: GeneratorInput,
        domain: Option<String>,
        record_in_history: bool,
    ) -> std::result::Result<GeneratedSecretDto, String> {
        dispatch_generate_secret(&state.backend, request, domain, record_in_history).await
    }

    #[tauri::command]
    pub fn measure_secret_strength(
        state: State<'_, AppState>,
        secret: String,
    ) -> GeneratorStrengthDto {
        dispatch_measure_secret_strength(&state.backend, secret)
    }

    #[tauri::command]
    pub async fn list_generator_history(
        state: State<'_, AppState>,
        limit: Option<usize>,
    ) -> std::result::Result<Vec<GeneratorHistorySummaryDto>, String> {
        dispatch_list_generator_history(&state.backend, limit).await
    }

    #[tauri::command]
    pub async fn reveal_generator_history_entry(
        state: State<'_, AppState>,
        id: String,
    ) -> std::result::Result<RevealedGeneratorEntryDto, String> {
        dispatch_reveal_generator_history_entry(&state.backend, id).await
    }

    #[tauri::command]
    pub async fn copy_generator_history_entry(
        state: State<'_, AppState>,
        id: String,
    ) -> std::result::Result<ClipboardStatusDto, String> {
        dispatch_copy_generator_history_entry(&state.backend, id).await
    }

    #[tauri::command]
    pub fn copy_generated_secret(
        state: State<'_, AppState>,
        secret: String,
    ) -> std::result::Result<ClipboardStatusDto, String> {
        dispatch_copy_generated_secret(&state.backend, &secret)
    }

    #[tauri::command]
    pub async fn clear_generator_history(
        state: State<'_, AppState>,
    ) -> std::result::Result<(), String> {
        dispatch_clear_generator_history(&state.backend).await
    }

    #[tauri::command]
    pub async fn preview_import(
        state: State<'_, AppState>,
        input: ImportPreviewInput,
    ) -> std::result::Result<ImportPreviewDto, String> {
        dispatch_preview_import(&state.backend, input).await
    }

    #[tauri::command]
    pub async fn commit_import(
        state: State<'_, AppState>,
        preview_id: String,
        default_policy: ImportConflictPolicyDto,
        overrides: Vec<ImportOverrideInput>,
        new_vault_personal: bool,
        continue_on_item_error: bool,
    ) -> std::result::Result<ImportApplyReportDto, String> {
        dispatch_commit_import(
            &state.backend,
            preview_id,
            default_policy,
            overrides,
            new_vault_personal,
            continue_on_item_error,
        )
        .await
    }

    #[tauri::command]
    pub async fn cancel_import(
        state: State<'_, AppState>,
        preview_id: String,
    ) -> std::result::Result<(), String> {
        dispatch_cancel_import(&state.backend, preview_id).await
    }

    #[tauri::command]
    pub fn inspect_dern_backup(
        state: State<'_, AppState>,
        data_b64: Option<String>,
    ) -> std::result::Result<BackupHeaderDto, String> {
        dispatch_inspect_dern_backup(&state.backend, data_b64.as_deref())
    }

    #[tauri::command]
    pub async fn export_dern_backup(
        state: State<'_, AppState>,
        reauth: ReauthInput,
        backup_password: String,
    ) -> std::result::Result<BackupExportSummaryDto, String> {
        dispatch_export_dern_backup(&state.backend, reauth, backup_password).await
    }

    #[tauri::command]
    pub async fn restore_dern_backup(
        state: State<'_, AppState>,
        data_b64: Option<String>,
        backup_password: String,
        default_policy: ImportConflictPolicyDto,
        new_vault_personal: bool,
    ) -> std::result::Result<ImportApplyReportDto, String> {
        dispatch_restore_dern_backup(
            &state.backend,
            data_b64,
            backup_password,
            default_policy,
            new_vault_personal,
        )
        .await
    }

    /// Starts an interactive `ATProto` OAuth loopback sign-in session.
    #[tauri::command]
    pub async fn start_oauth_sign_in(
        state: State<'_, AppState>,
        handle: String,
        plc_url: Option<String>,
        pds_url: Option<String>,
    ) -> std::result::Result<SignInSessionDto, String> {
        dispatch_start_oauth_sign_in(&state.backend, handle, plc_url, pds_url).await
    }

    /// Queries the current state of an OAuth loopback sign-in session.
    #[tauri::command]
    pub async fn sign_in_status(
        state: State<'_, AppState>,
        session_id: String,
    ) -> std::result::Result<SignInSessionDto, String> {
        dispatch_sign_in_status(&state.backend, session_id).await
    }

    /// Submits a manually pasted OAuth callback redirect URL.
    #[tauri::command]
    pub async fn submit_oauth_callback(
        state: State<'_, AppState>,
        session_id: String,
        callback_url: String,
    ) -> std::result::Result<SignInSessionDto, String> {
        dispatch_submit_oauth_callback(&state.backend, session_id, callback_url).await
    }

    /// Cancels an in-flight OAuth loopback sign-in session.
    #[tauri::command]
    pub async fn cancel_oauth_sign_in(
        state: State<'_, AppState>,
        session_id: String,
    ) -> std::result::Result<SignInSessionDto, String> {
        dispatch_cancel_oauth_sign_in(&state.backend, session_id).await
    }

    /// Validates and opens a safe external URL in the system browser.
    #[tauri::command]
    pub fn open_external_url(url: String) -> std::result::Result<(), String> {
        dispatch_open_external_url(&url)
    }

    /// Opens Dern's private downloads or backups folder in the file manager.
    #[tauri::command]
    pub fn open_saved_files_folder(
        state: State<'_, AppState>,
        folder: SavedFilesFolderDto,
    ) -> std::result::Result<String, String> {
        dispatch_open_saved_files_folder(&state.backend, folder)
    }

    /// Creates a brand-new hardware key account after OAuth sign-in and unlocks the desktop.
    #[tauri::command]
    pub async fn onboarding_init_passkey(
        state: State<'_, AppState>,
        input: OnboardingInitInput,
    ) -> std::result::Result<OnboardingInitResultDto, String> {
        dispatch_onboarding_init_passkey(&state.backend, input).await
    }

    /// Recovers an existing Dern account onto this desktop and unlocks it.
    #[tauri::command]
    pub async fn onboarding_recover(
        state: State<'_, AppState>,
        input: OnboardingRecoverInput,
    ) -> std::result::Result<OnboardingRecoverResultDto, String> {
        dispatch_onboarding_recover(&state.backend, input).await
    }

    /// Starts Joiner-side device pairing for an authenticated onboarding session.
    #[tauri::command]
    pub async fn onboarding_start_pairing(
        state: State<'_, AppState>,
        input: OnboardingPairInput,
    ) -> std::result::Result<PairingSessionView, String> {
        dispatch_onboarding_start_pairing(&state.backend, input)
            .await
            .map(PairingSessionView::from)
    }
}
