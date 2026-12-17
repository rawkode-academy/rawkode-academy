//! Typed command dispatchers for the pure-Rust desktop backend and optional
//! Tauri v2 `#[tauri::command]` IPC handlers.

use std::collections::BTreeMap;
use std::sync::Arc;

use dern_core::schema::ConfigModule;

use crate::backend::{
    DesktopBackend, RootAuthInput, SampleCueItemInput, open_browser_url, open_folder,
};
use crate::state::{
    AccountCheckDto, ApprovalRequestDto, AttachmentMetaDto, BackupExportSummaryDto,
    BackupHeaderDto, ClipboardStatusDto, CueEvalPreviewDto, DesktopStatusDto, DeviceTreeDto,
    GeneratedSecretDto, GeneratorHistorySummaryDto, GeneratorInput, GeneratorStrengthDto,
    ImportApplyReportDto, ImportConflictPolicyDto, ImportOverrideInput, ImportPreviewDto,
    ImportPreviewInput, ItemConflictDto, ItemDetailDto, ItemSummaryDto, ItemTypeSpecDto,
    ItemVersionDto, LockReasonDto, MemberDto, OnboardingInitInput, OnboardingInitResultDto,
    OnboardingPairInput, OnboardingRecoverInput, OnboardingRecoverResultDto, PairingSessionDto,
    PutItemInput, ReauthInput, RevealedFieldDto, RevealedGeneratorEntryDto, SavedAttachmentDto,
    SavedFilesFolderDto, SignInSessionDto, TotpDto, UnlockInput, VaultConfigDto, VaultSummaryDto,
    WatchtowerReportDto,
};

/// Shared application state managed by Tauri (or held directly in headless tests).
#[derive(Clone)]
pub struct AppState {
    /// Core desktop backend instance.
    pub backend: Arc<DesktopBackend>,
}

impl AppState {
    /// Creates an [`AppState`] wrapping `backend`.
    #[must_use]
    pub fn new(backend: Arc<DesktopBackend>) -> Self {
        Self { backend }
    }
}

fn map_err<T>(res: crate::state::Result<T>) -> std::result::Result<T, String> {
    res.map_err(|e| e.to_string())
}

/// Validates a launch URL so only `https://` or loopback `http://localhost` /
/// `http://127.0.0.1` URLs can ever be opened by the desktop app.
pub fn validate_launch_url(raw: &str) -> std::result::Result<String, String> {
    let trimmed = raw.trim();
    let parsed = url::Url::parse(trimmed).map_err(|e| format!("invalid URL: {e}"))?;
    match parsed.scheme() {
        "https" => Ok(parsed.to_string()),
        "http" => {
            let is_loopback = parsed
                .host_str()
                .is_some_and(|h| h.eq_ignore_ascii_case("localhost") || h == "127.0.0.1");
            if is_loopback {
                Ok(parsed.to_string())
            } else {
                Err("refusing non-HTTPS remote URL".into())
            }
        }
        other => Err(format!("refusing unsafe URL scheme {other:?}")),
    }
}

/// Returns current desktop lock, profile, protector, and queue status.
pub async fn dispatch_status(
    backend: &DesktopBackend,
) -> std::result::Result<DesktopStatusDto, String> {
    map_err(backend.status().await)
}

/// Unlocks the keyring using passphrase or OS/hardware `KeyProtector`.
pub async fn dispatch_unlock(
    backend: &DesktopBackend,
    input: UnlockInput,
    profile_did: Option<String>,
    idle_ttl_secs: Option<u64>,
) -> std::result::Result<DesktopStatusDto, String> {
    map_err(backend.unlock(input, profile_did, idle_ttl_secs).await)
}

/// Immediately locks and zeroizes all unlocked secrets and clipboard state.
pub async fn dispatch_lock_now(
    backend: &DesktopBackend,
    reason: Option<LockReasonDto>,
) -> std::result::Result<DesktopStatusDto, String> {
    map_err(
        backend
            .lock_now(reason.unwrap_or(LockReasonDto::Manual))
            .await,
    )
}

/// Resets the idle timer on user interaction.
pub async fn dispatch_touch_activity(
    backend: &DesktopBackend,
) -> std::result::Result<DesktopStatusDto, String> {
    map_err(backend.touch().await)
}

/// Checks idle/sleep-jump auto-lock state on demand.
pub async fn dispatch_check_auto_lock(
    backend: &DesktopBackend,
) -> std::result::Result<Option<LockReasonDto>, String> {
    Ok(backend.check_auto_lock().await)
}

/// Switches active profile (`Personal`, `Work`, `Family`).
pub async fn dispatch_switch_profile(
    backend: &DesktopBackend,
    did: String,
) -> std::result::Result<DesktopStatusDto, String> {
    map_err(backend.switch_profile(&did).await)
}

/// Lists accessible vaults.
pub async fn dispatch_list_vaults(
    backend: &DesktopBackend,
) -> std::result::Result<Vec<VaultSummaryDto>, String> {
    map_err(backend.list_vaults().await)
}

/// Creates a new personal or shared vault.
pub async fn dispatch_create_vault(
    backend: &DesktopBackend,
    name: String,
    personal: bool,
) -> std::result::Result<VaultSummaryDto, String> {
    map_err(backend.create_vault(&name, personal).await)
}

/// Joins a shared vault via invite link or reference + fingerprint.
pub async fn dispatch_join_vault(
    backend: &DesktopBackend,
    link_or_ref: String,
    fingerprint: Option<String>,
) -> std::result::Result<VaultSummaryDto, String> {
    map_err(
        backend
            .join_vault(&link_or_ref, fingerprint.as_deref())
            .await,
    )
}

/// Lists items across one or all vaults.
pub async fn dispatch_list_items(
    backend: &DesktopBackend,
    vault: Option<String>,
    include_archived: bool,
    include_trashed: bool,
) -> std::result::Result<Vec<ItemSummaryDto>, String> {
    map_err(
        backend
            .list_items(vault.as_deref(), include_archived, include_trashed)
            .await,
    )
}

/// Fuzzy sub-10ms Spotlight search across all unlocked accounts and vaults.
pub async fn dispatch_search_spotlight(
    backend: &DesktopBackend,
    query: String,
    limit: Option<usize>,
) -> std::result::Result<Vec<ItemSummaryDto>, String> {
    map_err(backend.search_spotlight(&query, limit.unwrap_or(40)).await)
}

/// Reads an actively viewed item (secrets masked).
pub async fn dispatch_get_item(
    backend: &DesktopBackend,
    vault: String,
    name_or_id: String,
) -> std::result::Result<ItemDetailDto, String> {
    map_err(backend.get_item(&vault, &name_or_id).await)
}

/// Reveals one actively viewed field (never passkey privateKey).
pub async fn dispatch_reveal_field(
    backend: &DesktopBackend,
    vault: String,
    item_id: String,
    scope: String,
    key: String,
) -> std::result::Result<RevealedFieldDto, String> {
    map_err(
        backend
            .reveal_item_field(&vault, &item_id, &scope, &key)
            .await,
    )
}

/// Copies a field or TOTP code directly via concealed clipboard in Rust.
pub async fn dispatch_copy_field(
    backend: &DesktopBackend,
    vault: String,
    item_id: String,
    scope: String,
    key: String,
) -> std::result::Result<ClipboardStatusDto, String> {
    map_err(
        backend
            .copy_item_field(&vault, &item_id, &scope, &key)
            .await,
    )
}

/// Computes live RFC 6238 TOTP code.
pub async fn dispatch_get_totp(
    backend: &DesktopBackend,
    vault: String,
    name_or_id: String,
) -> std::result::Result<TotpDto, String> {
    map_err(backend.get_totp(&vault, &name_or_id).await)
}

/// Creates or updates a rich item.
pub async fn dispatch_put_item(
    backend: &DesktopBackend,
    input: PutItemInput,
) -> std::result::Result<ItemDetailDto, String> {
    map_err(backend.put_item(input).await)
}

/// Moves an item to Trash.
pub async fn dispatch_trash_item(
    backend: &DesktopBackend,
    vault: String,
    name_or_id: String,
) -> std::result::Result<(), String> {
    map_err(backend.trash_item(&vault, &name_or_id).await)
}

/// Restores a trashed item from Trash.
pub async fn dispatch_restore_trashed_item(
    backend: &DesktopBackend,
    vault: String,
    name_or_id: String,
) -> std::result::Result<ItemDetailDto, String> {
    map_err(backend.restore_trashed_item(&vault, &name_or_id).await)
}

/// Permanently purges a trashed item.
pub async fn dispatch_purge_trashed_item(
    backend: &DesktopBackend,
    vault: String,
    name_or_id: String,
) -> std::result::Result<(), String> {
    map_err(backend.purge_trashed_item(&vault, &name_or_id).await)
}

/// Updates favourite flag.
pub async fn dispatch_set_favorite(
    backend: &DesktopBackend,
    vault: String,
    name_or_id: String,
    favorite: bool,
) -> std::result::Result<ItemDetailDto, String> {
    map_err(backend.set_favorite(&vault, &name_or_id, favorite).await)
}

/// Updates archived flag.
pub async fn dispatch_set_archived(
    backend: &DesktopBackend,
    vault: String,
    name_or_id: String,
    archived: bool,
) -> std::result::Result<ItemDetailDto, String> {
    map_err(backend.set_archived(&vault, &name_or_id, archived).await)
}

/// Returns verified item version history and diffs.
pub async fn dispatch_item_history(
    backend: &DesktopBackend,
    vault: String,
    name_or_id: String,
) -> std::result::Result<Vec<ItemVersionDto>, String> {
    map_err(backend.item_history(&vault, &name_or_id).await)
}

/// Restores a historical version with 1 click.
pub async fn dispatch_restore_version(
    backend: &DesktopBackend,
    vault: String,
    name_or_id: String,
    version: u64,
) -> std::result::Result<ItemDetailDto, String> {
    map_err(
        backend
            .restore_item_version(&vault, &name_or_id, version)
            .await,
    )
}

/// Lists concurrent conflict copies in a vault.
pub async fn dispatch_list_conflicts(
    backend: &DesktopBackend,
    vault: String,
) -> std::result::Result<Vec<ItemConflictDto>, String> {
    map_err(backend.list_conflicts(&vault).await)
}

/// Resolves an item conflict by promoting a branch digest.
pub async fn dispatch_resolve_conflict(
    backend: &DesktopBackend,
    vault: String,
    item_id: String,
    branch_digest_hex: String,
) -> std::result::Result<ItemDetailDto, String> {
    map_err(
        backend
            .resolve_conflict(&vault, &item_id, &branch_digest_hex)
            .await,
    )
}

/// Encrypts and uploads a file attachment.
pub async fn dispatch_upload_attachment(
    backend: &DesktopBackend,
    vault: String,
    item_name_or_id: String,
    filename: String,
    mime_type: String,
    data_b64: String,
) -> std::result::Result<AttachmentMetaDto, String> {
    map_err(
        backend
            .upload_attachment(&vault, &item_name_or_id, &filename, &mime_type, &data_b64)
            .await,
    )
}

/// Downloads, verifies, and decrypts an attachment into a new `0600` file
/// in Dern's private downloads directory. The backend chooses the path.
pub async fn dispatch_download_attachment(
    backend: &DesktopBackend,
    vault: String,
    item_name_or_id: String,
    blob_id: String,
) -> std::result::Result<SavedAttachmentDto, String> {
    map_err(
        backend
            .download_attachment(&vault, &item_name_or_id, &blob_id)
            .await,
    )
}

/// Deletes an encrypted attachment.
pub async fn dispatch_delete_attachment(
    backend: &DesktopBackend,
    vault: String,
    item_name_or_id: String,
    blob_id: String,
) -> std::result::Result<ItemDetailDto, String> {
    map_err(
        backend
            .delete_attachment(&vault, &item_name_or_id, &blob_id)
            .await,
    )
}

/// Generates a random password.
pub fn dispatch_generate_password(backend: &DesktopBackend, length: u32, symbols: bool) -> String {
    backend.generate_password(length, symbols)
}

/// Copies a generated password directly to concealed clipboard.
pub fn dispatch_copy_generated_password(
    backend: &DesktopBackend,
    password: &str,
) -> std::result::Result<ClipboardStatusDto, String> {
    map_err(backend.copy_generated_password(password))
}

/// Queries concealed clipboard status.
pub fn dispatch_clipboard_status(backend: &DesktopBackend) -> ClipboardStatusDto {
    backend.clipboard_status()
}

/// Immediately clears concealed clipboard.
pub fn dispatch_wipe_clipboard(
    backend: &DesktopBackend,
) -> std::result::Result<ClipboardStatusDto, String> {
    map_err(backend.wipe_clipboard())
}

/// Lists built-in CUE core item types.
pub fn dispatch_list_core_types(backend: &DesktopBackend) -> Vec<ItemTypeSpecDto> {
    backend.list_core_types()
}

/// Reads a vault's CUE config module and diff state.
pub async fn dispatch_get_cue_config(
    backend: &DesktopBackend,
    vault: String,
) -> std::result::Result<VaultConfigDto, String> {
    map_err(backend.get_cue_config(&vault).await)
}

/// Pulls latest remote CUE config module into the working copy.
pub async fn dispatch_pull_cue_config(
    backend: &DesktopBackend,
    vault: String,
) -> std::result::Result<VaultConfigDto, String> {
    map_err(backend.pull_cue_config(&vault).await)
}

/// Live-evaluates a draft CUE module in memory with derived field preview.
pub async fn dispatch_preview_cue_config(
    backend: &DesktopBackend,
    vault: String,
    files: BTreeMap<String, String>,
    sample_item: Option<SampleCueItemInput>,
) -> std::result::Result<CueEvalPreviewDto, String> {
    map_err(backend.preview_cue_config(&vault, files, sample_item).await)
}

/// Pushes a modified CUE config module to the vault.
pub async fn dispatch_push_cue_config(
    backend: &DesktopBackend,
    vault: String,
    files: ConfigModule,
    base_version: Option<u64>,
) -> std::result::Result<VaultConfigDto, String> {
    map_err(backend.push_cue_config(&vault, files, base_version).await)
}

/// Fetches the device vouch tree with precomputed cascade revocations.
pub async fn dispatch_get_device_tree(
    backend: &DesktopBackend,
) -> std::result::Result<DeviceTreeDto, String> {
    map_err(backend.get_device_tree().await)
}

/// Revokes a device (and all vouched descendants) and rotates owned vaults.
pub async fn dispatch_revoke_device(
    backend: &DesktopBackend,
    device_id: String,
    auth: Option<RootAuthInput>,
) -> std::result::Result<Vec<String>, String> {
    map_err(backend.revoke_device(&device_id, auth).await)
}

/// Starts Sponsor-side QR device pairing.
pub async fn dispatch_start_pairing_sponsor(
    backend: &DesktopBackend,
    ticket: Option<String>,
    root_auth: Option<RootAuthInput>,
    reauth: Option<ReauthInput>,
) -> std::result::Result<PairingSessionDto, String> {
    map_err(
        backend
            .start_pairing_sponsor(ticket, root_auth, reauth)
            .await,
    )
}

/// Starts Joiner-side QR device pairing.
pub async fn dispatch_start_pairing_joiner(
    backend: &DesktopBackend,
    device_name: String,
    kind: String,
    ticket: Option<String>,
) -> std::result::Result<PairingSessionDto, String> {
    map_err(
        backend
            .start_pairing_joiner(device_name, &kind, ticket)
            .await,
    )
}

/// Polls active pairing session status.
pub async fn dispatch_pairing_status(
    backend: &DesktopBackend,
    session_id: String,
) -> std::result::Result<PairingSessionDto, String> {
    map_err(backend.pairing_status(&session_id).await)
}

/// Approves or rejects the 8-digit SAS comparison on a pairing session.
pub async fn dispatch_respond_pairing(
    backend: &DesktopBackend,
    session_id: String,
    approved: bool,
) -> std::result::Result<PairingSessionDto, String> {
    map_err(backend.respond_pairing(&session_id, approved).await)
}

/// Lists vault members and TTL grant statuses.
pub async fn dispatch_list_members(
    backend: &DesktopBackend,
    vault: String,
) -> std::result::Result<Vec<MemberDto>, String> {
    map_err(backend.list_members(&vault).await)
}

/// Checks an account's published root fingerprint before confirming/sharing.
pub async fn dispatch_check_account(
    backend: &DesktopBackend,
    handle_or_did: String,
) -> std::result::Result<AccountCheckDto, String> {
    map_err(backend.check_account(&handle_or_did).await)
}

/// Pins an account's root fingerprint after out-of-band check.
pub async fn dispatch_confirm_account(
    backend: &DesktopBackend,
    did: String,
    fingerprint: String,
    reauth: ReauthInput,
) -> std::result::Result<AccountCheckDto, String> {
    map_err(backend.confirm_account(&did, &fingerprint, reauth).await)
}

/// Shares a vault with a member role and optional TTL grant.
pub async fn dispatch_share_vault(
    backend: &DesktopBackend,
    vault: String,
    did: String,
    role: String,
    ttl_secs: Option<u64>,
    reauth: Option<ReauthInput>,
) -> std::result::Result<String, String> {
    map_err(
        backend
            .share_vault(&vault, &did, &role, ttl_secs, reauth)
            .await,
    )
}

/// Removes a member from a vault and rotates its key.
pub async fn dispatch_unshare_vault(
    backend: &DesktopBackend,
    vault: String,
    did: String,
) -> std::result::Result<u64, String> {
    map_err(backend.unshare_vault(&vault, &did).await)
}

/// Sweeps expired grants and revoked member devices.
pub async fn dispatch_sweep_vault(
    backend: &DesktopBackend,
    vault: String,
) -> std::result::Result<Vec<String>, String> {
    map_err(backend.sweep_vault(&vault).await)
}

/// Rotates a vault's key.
pub async fn dispatch_rotate_vault(
    backend: &DesktopBackend,
    vault: String,
) -> std::result::Result<u64, String> {
    map_err(backend.rotate_vault(&vault).await)
}

/// Lists Authorization Host requests.
pub fn dispatch_list_approvals(backend: &DesktopBackend) -> Vec<ApprovalRequestDto> {
    backend.list_approvals()
}

/// Resolves a pending Authorization Host request.
pub async fn dispatch_resolve_approval(
    backend: &DesktopBackend,
    id: String,
    approved: bool,
    confirm_code: Option<String>,
) -> std::result::Result<ApprovalRequestDto, String> {
    map_err(
        backend
            .resolve_approval(&id, approved, confirm_code.as_deref())
            .await,
    )
}

/// Runs Watchtower security audit across unlocked vaults and OAuth sessions.
pub async fn dispatch_run_watchtower(
    backend: &DesktopBackend,
    check_breaches: bool,
    include_archived: bool,
) -> std::result::Result<WatchtowerReportDto, String> {
    map_err(
        backend
            .run_watchtower(check_breaches, include_archived)
            .await,
    )
}

/// Dismisses or restores a Watchtower alert in encrypted `AccountIndex`.
pub async fn dispatch_dismiss_watchtower_alert(
    backend: &DesktopBackend,
    dismissal_id: String,
    dismiss: bool,
) -> std::result::Result<(), String> {
    map_err(
        backend
            .dismiss_watchtower_alert(&dismissal_id, dismiss)
            .await,
    )
}

/// Generates a secret via unified `dern_core::generate` and optionally records
/// it in encrypted 30-day Turso `generator_history`.
pub async fn dispatch_generate_secret(
    backend: &DesktopBackend,
    request: GeneratorInput,
    domain: Option<String>,
    record_in_history: bool,
) -> std::result::Result<GeneratedSecretDto, String> {
    map_err(
        backend
            .generate_secret(request, domain, record_in_history)
            .await,
    )
}

/// Measures live Shannon and effective entropy metrics for a candidate secret.
pub fn dispatch_measure_secret_strength(
    backend: &DesktopBackend,
    secret: String,
) -> GeneratorStrengthDto {
    backend.measure_secret_strength(secret)
}

/// Lists encrypted generator history summaries (masked by default).
pub async fn dispatch_list_generator_history(
    backend: &DesktopBackend,
    limit: Option<usize>,
) -> std::result::Result<Vec<GeneratorHistorySummaryDto>, String> {
    map_err(backend.list_generator_history(limit).await)
}

/// Explicitly reveals one generator history entry by ID.
pub async fn dispatch_reveal_generator_history_entry(
    backend: &DesktopBackend,
    id: String,
) -> std::result::Result<RevealedGeneratorEntryDto, String> {
    map_err(backend.reveal_generator_history_entry(&id).await)
}

/// Copies a single generator history entry directly via concealed clipboard.
pub async fn dispatch_copy_generator_history_entry(
    backend: &DesktopBackend,
    id: String,
) -> std::result::Result<ClipboardStatusDto, String> {
    map_err(backend.copy_generator_history_entry(&id).await)
}

/// Copies a newly generated secret directly to concealed clipboard.
pub fn dispatch_copy_generated_secret(
    backend: &DesktopBackend,
    secret: &str,
) -> std::result::Result<ClipboardStatusDto, String> {
    map_err(backend.copy_generated_secret(secret))
}

/// Permanently clears all locally recorded encrypted generator history.
pub async fn dispatch_clear_generator_history(
    backend: &DesktopBackend,
) -> std::result::Result<(), String> {
    map_err(backend.clear_generator_history().await)
}

/// Parses an import file and builds a non-secret dry-run preview & conflict list.
pub async fn dispatch_preview_import(
    backend: &DesktopBackend,
    input: ImportPreviewInput,
) -> std::result::Result<ImportPreviewDto, String> {
    map_err(backend.preview_import(input).await)
}

/// Commits a staged dry-run import batch with the selected conflict policy.
pub async fn dispatch_commit_import(
    backend: &DesktopBackend,
    preview_id: String,
    default_policy: ImportConflictPolicyDto,
    overrides: Vec<ImportOverrideInput>,
    new_vault_personal: bool,
    continue_on_item_error: bool,
) -> std::result::Result<ImportApplyReportDto, String> {
    map_err(
        backend
            .commit_import(
                &preview_id,
                default_policy,
                overrides,
                new_vault_personal,
                continue_on_item_error,
            )
            .await,
    )
}

/// Cancels and zeroizes a staged dry-run import batch.
pub async fn dispatch_cancel_import(
    backend: &DesktopBackend,
    preview_id: String,
) -> std::result::Result<(), String> {
    map_err(backend.cancel_import(&preview_id).await)
}

/// Inspects the authenticated metadata header of a `.dern-backup` archive.
pub fn dispatch_inspect_dern_backup(
    backend: &DesktopBackend,
    data_b64: Option<&str>,
) -> std::result::Result<BackupHeaderDto, String> {
    map_err(backend.inspect_dern_backup(data_b64))
}

/// Exports all readable vaults into an encrypted `.dern-backup` archive,
/// after fresh re-authentication.
pub async fn dispatch_export_dern_backup(
    backend: &DesktopBackend,
    reauth: ReauthInput,
    backup_password: String,
) -> std::result::Result<BackupExportSummaryDto, String> {
    map_err(backend.export_dern_backup(reauth, backup_password).await)
}

/// Decrypts and restores a `.dern-backup` archive into the active account.
pub async fn dispatch_restore_dern_backup(
    backend: &DesktopBackend,
    data_b64: Option<String>,
    backup_password: String,
    default_policy: ImportConflictPolicyDto,
    new_vault_personal: bool,
) -> std::result::Result<ImportApplyReportDto, String> {
    map_err(
        backend
            .restore_dern_backup(
                data_b64.as_deref(),
                backup_password,
                default_policy,
                new_vault_personal,
            )
            .await,
    )
}

/// Starts an interactive `ATProto` OAuth loopback sign-in session.
pub async fn dispatch_start_oauth_sign_in(
    backend: &DesktopBackend,
    handle: String,
    plc_url: Option<String>,
    pds_url: Option<String>,
) -> std::result::Result<SignInSessionDto, String> {
    map_err(backend.start_oauth_sign_in(handle, plc_url, pds_url).await)
}

/// Queries the current state of an OAuth loopback sign-in session.
pub async fn dispatch_sign_in_status(
    backend: &DesktopBackend,
    session_id: String,
) -> std::result::Result<SignInSessionDto, String> {
    map_err(backend.sign_in_status(&session_id).await)
}

/// Submits a manually pasted OAuth callback redirect URL.
pub async fn dispatch_submit_oauth_callback(
    backend: &DesktopBackend,
    session_id: String,
    callback_url: String,
) -> std::result::Result<SignInSessionDto, String> {
    map_err(
        backend
            .submit_oauth_callback(&session_id, callback_url)
            .await,
    )
}

/// Cancels an in-flight OAuth loopback sign-in session.
pub async fn dispatch_cancel_oauth_sign_in(
    backend: &DesktopBackend,
    session_id: String,
) -> std::result::Result<SignInSessionDto, String> {
    map_err(backend.cancel_oauth_sign_in(&session_id).await)
}

/// Validates and opens an external `https://` or loopback `http://` URL in the
/// system browser, scrubbing `DERN_*` variables from the child process.
pub fn dispatch_open_external_url(url: &str) -> std::result::Result<(), String> {
    map_err(open_browser_url(url))
}

/// Opens Dern's private downloads or backups folder in the system file
/// manager and returns its path. The backend picks the folder.
pub fn dispatch_open_saved_files_folder(
    backend: &DesktopBackend,
    folder: SavedFilesFolderDto,
) -> std::result::Result<String, String> {
    map_err(backend.saved_files_folder(folder).and_then(|directory| {
        open_folder(&directory)?;
        Ok(directory.display().to_string())
    }))
}

/// Creates a brand-new hardware key account after OAuth sign-in, saves the `0600`
/// Emergency Kit PDF, and unlocks the desktop.
pub async fn dispatch_onboarding_init_passkey(
    backend: &DesktopBackend,
    input: OnboardingInitInput,
) -> std::result::Result<OnboardingInitResultDto, String> {
    map_err(backend.onboarding_init_passkey(input).await)
}

/// Recovers an existing Dern account onto this desktop using hardware key or a
/// legacy Recovery Kit, and unlocks the desktop.
pub async fn dispatch_onboarding_recover(
    backend: &DesktopBackend,
    input: OnboardingRecoverInput,
) -> std::result::Result<OnboardingRecoverResultDto, String> {
    map_err(backend.onboarding_recover(input).await)
}

/// Starts Joiner-side device pairing for an authenticated onboarding session.
pub async fn dispatch_onboarding_start_pairing(
    backend: &DesktopBackend,
    input: OnboardingPairInput,
) -> std::result::Result<PairingSessionDto, String> {
    map_err(backend.onboarding_start_pairing(input).await)
}
