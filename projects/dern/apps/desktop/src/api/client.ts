import type {
  AccountCheck,
  ApprovalRequest,
  AttachmentMeta,
  BackupExportSummary,
  BackupHeader,
  ClipboardStatus,
  CueEvalPreview,
  DesktopStatus,
  DeviceTree,
  GeneratedSecret,
  GeneratorHistorySummary,
  GeneratorInput,
  GeneratorStrength,
  ImportApplyReport,
  ImportConflictPolicy,
  ImportOverrideInput,
  ImportPreview,
  ImportPreviewInput,
  ItemConflict,
  ItemDetail,
  ItemSummary,
  ItemTypeSpec,
  ItemVersion,
  LockReason,
  MemberInfo,
  OnboardingInitInput,
  OnboardingInitResult,
  OnboardingPairInput,
  OnboardingRecoverInput,
  OnboardingRecoverResult,
  PairingSession,
  PutItemInput,
  ReauthInput,
  RevealedField,
  RevealedGeneratorEntry,
  RootAuthInput,
  SampleCueItemInput,
  SavedAttachment,
  SavedFilesFolder,
  SignInSession,
  TotpResult,
  UnlockInput,
  VaultConfig,
  VaultSummary,
  WatchtowerReport,
} from '../types';
import { createPreviewHost } from './previewHost';

export interface DesktopApi {
  status(): Promise<DesktopStatus>;
  unlock(input: UnlockInput, profileDid?: string, idleTtlSecs?: number): Promise<DesktopStatus>;
  lockNow(reason?: LockReason): Promise<DesktopStatus>;
  /**
   * Calls `handler` whenever the backend locks, including locks it starts
   * itself (idle timeout, sleep, OS screen lock). Returns an unsubscribe.
   */
  onLocked(handler: (reason: LockReason) => void): () => void;
  touchActivity(): Promise<DesktopStatus>;
  switchProfile(did: string): Promise<DesktopStatus>;

  listVaults(): Promise<VaultSummary[]>;
  createVault(name: string, personal: boolean): Promise<VaultSummary>;
  joinVault(linkOrRef: string, fingerprint?: string): Promise<VaultSummary>;

  listItems(vault?: string, includeArchived?: boolean, includeTrashed?: boolean): Promise<ItemSummary[]>;
  searchSpotlight(query: string, limit?: number): Promise<ItemSummary[]>;
  getItem(vault: string, nameOrId: string): Promise<ItemDetail>;
  revealField(vault: string, itemId: string, scope: string, key: string): Promise<RevealedField>;
  copyField(vault: string, itemId: string, scope: string, key: string): Promise<ClipboardStatus>;
  getTotp(vault: string, nameOrId: string): Promise<TotpResult>;
  putItem(input: PutItemInput): Promise<ItemDetail>;
  trashItem(vault: string, nameOrId: string): Promise<void>;
  restoreTrashedItem(vault: string, nameOrId: string): Promise<ItemDetail>;
  purgeTrashedItem(vault: string, nameOrId: string): Promise<void>;
  setFavorite(vault: string, nameOrId: string, favorite: boolean): Promise<ItemDetail>;
  setArchived(vault: string, nameOrId: string, archived: boolean): Promise<ItemDetail>;

  itemHistory(vault: string, nameOrId: string): Promise<ItemVersion[]>;
  restoreVersion(vault: string, nameOrId: string, version: number): Promise<ItemDetail>;
  listConflicts(vault: string): Promise<ItemConflict[]>;
  resolveConflict(vault: string, itemId: string, branchDigestHex: string): Promise<ItemDetail>;

  uploadAttachment(
    vault: string,
    itemNameOrId: string,
    filename: string,
    mimeType: string,
    dataB64: string,
  ): Promise<AttachmentMeta>;
  /** The backend chooses where the file is saved and returns that path. */
  downloadAttachment(vault: string, itemNameOrId: string, blobId: string): Promise<SavedAttachment>;
  deleteAttachment(vault: string, itemNameOrId: string, blobId: string): Promise<ItemDetail>;

  generatePassword(length: number, symbols: boolean): Promise<string>;
  copyGeneratedPassword(password: string): Promise<ClipboardStatus>;
  clipboardStatus(): Promise<ClipboardStatus>;
  wipeClipboard(): Promise<ClipboardStatus>;

  listCoreTypes(): Promise<ItemTypeSpec[]>;
  getCueConfig(vault: string): Promise<VaultConfig>;
  pullCueConfig(vault: string): Promise<VaultConfig>;
  previewCueConfig(
    vault: string,
    files: Record<string, string>,
    sampleItem?: SampleCueItemInput,
  ): Promise<CueEvalPreview>;
  pushCueConfig(
    vault: string,
    files: Record<string, string>,
    baseVersion?: number,
  ): Promise<VaultConfig>;

  getDeviceTree(): Promise<DeviceTree>;
  revokeDevice(deviceId: string, auth?: RootAuthInput): Promise<string[]>;
  startPairingSponsor(
    ticket?: string,
    rootAuth?: RootAuthInput,
    reauth?: ReauthInput,
  ): Promise<PairingSession>;
  startPairingJoiner(deviceName: string, kind: string, ticket?: string): Promise<PairingSession>;
  pairingStatus(sessionId: string): Promise<PairingSession>;
  respondPairing(sessionId: string, approved: boolean): Promise<PairingSession>;

  listMembers(vault: string): Promise<MemberInfo[]>;
  checkAccount(handleOrDid: string): Promise<AccountCheck>;
  confirmAccount(did: string, fingerprint: string, reauth: ReauthInput): Promise<AccountCheck>;
  shareVault(
    vault: string,
    did: string,
    role: string,
    ttlSecs?: number,
    reauth?: ReauthInput,
  ): Promise<string>;
  unshareVault(vault: string, did: string): Promise<number>;
  sweepVault(vault: string): Promise<string[]>;
  rotateVault(vault: string): Promise<number>;


  listApprovals(): Promise<ApprovalRequest[]>;
  resolveApproval(id: string, approved: boolean, confirmCode?: string): Promise<ApprovalRequest>;
  validateUrl(url: string): Promise<string>;

  runWatchtower(checkBreaches: boolean, includeArchived?: boolean): Promise<WatchtowerReport>;
  dismissWatchtowerAlert(dismissalId: string, dismiss: boolean): Promise<void>;

  generateSecret(
    request: GeneratorInput,
    domain?: string,
    recordInHistory?: boolean,
  ): Promise<GeneratedSecret>;
  measureSecretStrength(secret: string): Promise<GeneratorStrength>;
  listGeneratorHistory(limit?: number): Promise<GeneratorHistorySummary[]>;
  revealGeneratorHistoryEntry(id: string): Promise<RevealedGeneratorEntry>;
  copyGeneratorHistoryEntry(id: string): Promise<ClipboardStatus>;
  copyGeneratedSecret(secret: string): Promise<ClipboardStatus>;
  clearGeneratorHistory(): Promise<void>;

  previewImport(input: ImportPreviewInput): Promise<ImportPreview>;
  commitImport(
    previewId: string,
    defaultPolicy: ImportConflictPolicy,
    overrides: ImportOverrideInput[],
    newVaultPersonal: boolean,
    continueOnItemError: boolean,
  ): Promise<ImportApplyReport>;
  cancelImport(previewId: string): Promise<void>;
  inspectDernBackup(dataB64: string): Promise<BackupHeader>;
  exportDernBackup(reauth: ReauthInput, backupPassword: string): Promise<BackupExportSummary>;
  restoreDernBackup(
    backupPassword: string,
    defaultPolicy: ImportConflictPolicy,
    newVaultPersonal: boolean,
    dataB64: string,
  ): Promise<ImportApplyReport>;

  startOauthSignIn(handle: string, plcUrl?: string, pdsUrl?: string): Promise<SignInSession>;
  signInStatus(sessionId: string): Promise<SignInSession>;
  submitOauthCallback(sessionId: string, callbackUrl: string): Promise<SignInSession>;
  cancelOauthSignIn(sessionId: string): Promise<SignInSession>;
  openExternalUrl(url: string): Promise<void>;
  /** Opens the backend's private downloads or backups folder; returns its path. */
  openSavedFilesFolder(folder: SavedFilesFolder): Promise<string>;
  onboardingInitPasskey(input: OnboardingInitInput): Promise<OnboardingInitResult>;
  onboardingRecover(input: OnboardingRecoverInput): Promise<OnboardingRecoverResult>;
  onboardingStartPairing(input: OnboardingPairInput): Promise<PairingSession>;
}

interface TauriInternals {
  invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T>;
  transformCallback?(callback: (message: unknown) => void, once?: boolean): number;
}

interface TauriEventPluginInternals {
  unregisterListener?(event: string, eventId: number): void;
}

export function isTauriRuntime(): boolean {
  return (
    typeof window !== 'undefined' &&
    typeof (window as unknown as { __TAURI_INTERNALS__?: TauriInternals }).__TAURI_INTERNALS__
      ?.invoke === 'function'
  );
}

async function tauriInvoke<T>(cmd: string, args: Record<string, unknown> = {}): Promise<T> {
  const internals = (window as unknown as { __TAURI_INTERNALS__?: TauriInternals })
    .__TAURI_INTERNALS__;
  if (!internals) {
    throw new Error('Tauri IPC runtime unavailable');
  }
  return internals.invoke<T>(cmd, args);
}

/**
 * Subscribes to a Tauri event through the IPC runtime, as
 * `@tauri-apps/api/event` does, and returns an unsubscribe function.
 */
function listenTauriEvent<T>(event: string, handler: (payload: T) => void): () => void {
  const internals = (window as unknown as { __TAURI_INTERNALS__?: TauriInternals })
    .__TAURI_INTERNALS__;
  if (!internals?.transformCallback) {
    return () => {};
  }
  let disposed = false;
  let eventId: number | null = null;
  const unlisten = (id: number) => {
    (
      window as unknown as { __TAURI_EVENT_PLUGIN_INTERNALS__?: TauriEventPluginInternals }
    ).__TAURI_EVENT_PLUGIN_INTERNALS__?.unregisterListener?.(event, id);
    void internals.invoke('plugin:event|unlisten', { event, eventId: id }).catch(() => {});
  };
  const callbackId = internals.transformCallback((message) => {
    handler((message as { payload: T }).payload);
  });
  internals
    .invoke<number>('plugin:event|listen', { event, target: { kind: 'Any' }, handler: callbackId })
    .then((id) => {
      if (disposed) {
        unlisten(id);
      } else {
        eventId = id;
      }
    })
    .catch(() => {});
  return () => {
    disposed = true;
    if (eventId !== null) {
      unlisten(eventId);
      eventId = null;
    }
  };
}

export function createTauriApi(): DesktopApi {
  return {
    status: () => tauriInvoke('status'),
    unlock: (input, profileDid, idleTtlSecs) =>
      tauriInvoke('unlock', { input, profileDid, idleTtlSecs }),
    lockNow: (reason) => tauriInvoke('lock_now', { reason }),
    onLocked: (handler) => listenTauriEvent<LockReason>('dern://locked', handler),
    touchActivity: () => tauriInvoke('touch_activity'),
    switchProfile: (did) => tauriInvoke('switch_profile', { did }),

    listVaults: () => tauriInvoke('list_vaults'),
    createVault: (name, personal) => tauriInvoke('create_vault', { name, personal }),
    joinVault: (linkOrRef, fingerprint) =>
      tauriInvoke('join_vault', { linkOrRef, fingerprint }),

    listItems: (vault, includeArchived = false, includeTrashed = false) =>
      tauriInvoke('list_items', { vault, includeArchived, includeTrashed }),
    searchSpotlight: (query, limit) => tauriInvoke('search_spotlight', { query, limit }),
    getItem: (vault, nameOrId) => tauriInvoke('get_item', { vault, nameOrId }),
    revealField: (vault, itemId, scope, key) =>
      tauriInvoke('reveal_field', { vault, itemId, scope, key }),
    copyField: (vault, itemId, scope, key) =>
      tauriInvoke('copy_field', { vault, itemId, scope, key }),
    getTotp: (vault, nameOrId) => tauriInvoke('get_totp', { vault, nameOrId }),
    putItem: (input) => tauriInvoke('put_item', { input }),
    trashItem: (vault, nameOrId) => tauriInvoke('trash_item', { vault, nameOrId }),
    restoreTrashedItem: (vault, nameOrId) =>
      tauriInvoke('restore_trashed_item', { vault, nameOrId }),
    purgeTrashedItem: (vault, nameOrId) =>
      tauriInvoke('purge_trashed_item', { vault, nameOrId }),
    setFavorite: (vault, nameOrId, favorite) =>
      tauriInvoke('set_favorite', { vault, nameOrId, favorite }),
    setArchived: (vault, nameOrId, archived) =>
      tauriInvoke('set_archived', { vault, nameOrId, archived }),

    itemHistory: (vault, nameOrId) => tauriInvoke('item_history', { vault, nameOrId }),
    restoreVersion: (vault, nameOrId, version) =>
      tauriInvoke('restore_version', { vault, nameOrId, version }),
    listConflicts: (vault) => tauriInvoke('list_conflicts', { vault }),
    resolveConflict: (vault, itemId, branchDigestHex) =>
      tauriInvoke('resolve_conflict', { vault, itemId, branchDigestHex }),

    uploadAttachment: (vault, itemNameOrId, filename, mimeType, dataB64) =>
      tauriInvoke('upload_attachment', {
        vault,
        itemNameOrId,
        filename,
        mimeType,
        dataB64,
      }),
    downloadAttachment: (vault, itemNameOrId, blobId) =>
      tauriInvoke('download_attachment', { vault, itemNameOrId, blobId }),
    deleteAttachment: (vault, itemNameOrId, blobId) =>
      tauriInvoke('delete_attachment', { vault, itemNameOrId, blobId }),

    generatePassword: (length, symbols) => tauriInvoke('generate_password', { length, symbols }),
    copyGeneratedPassword: (password) => tauriInvoke('copy_generated_password', { password }),
    clipboardStatus: () => tauriInvoke('clipboard_status'),
    wipeClipboard: () => tauriInvoke('wipe_clipboard'),

    listCoreTypes: () => tauriInvoke('list_core_types'),
    getCueConfig: (vault) => tauriInvoke('get_cue_config', { vault }),
    pullCueConfig: (vault) => tauriInvoke('pull_cue_config', { vault }),
    previewCueConfig: (vault, files, sampleItem) =>
      tauriInvoke('preview_cue_config', { vault, files, sampleItem }),
    pushCueConfig: (vault, files, baseVersion) =>
      tauriInvoke('push_cue_config', { vault, files, baseVersion }),

    getDeviceTree: () => tauriInvoke('get_device_tree'),
    revokeDevice: (deviceId, auth) => tauriInvoke('revoke_device', { deviceId, auth }),
    startPairingSponsor: (ticket, rootAuth, reauth) =>
      tauriInvoke('start_pairing_sponsor', { ticket, rootAuth, reauth }),
    startPairingJoiner: (deviceName, kind, ticket) =>
      tauriInvoke('start_pairing_joiner', { deviceName, kind, ticket }),
    pairingStatus: (sessionId) => tauriInvoke('pairing_status', { sessionId }),
    respondPairing: (sessionId, approved) =>
      tauriInvoke('respond_pairing', { sessionId, approved }),

    listMembers: (vault) => tauriInvoke('list_members', { vault }),
    checkAccount: (handleOrDid) => tauriInvoke('check_account', { handleOrDid }),
    confirmAccount: (did, fingerprint, reauth) =>
      tauriInvoke('confirm_account', { did, fingerprint, reauth }),
    shareVault: (vault, did, role, ttlSecs, reauth) =>
      tauriInvoke('share_vault', { vault, did, role, ttlSecs, reauth }),
    unshareVault: (vault, did) => tauriInvoke('unshare_vault', { vault, did }),
    sweepVault: (vault) => tauriInvoke('sweep_vault', { vault }),
    rotateVault: (vault) => tauriInvoke('rotate_vault', { vault }),


    listApprovals: () => tauriInvoke('list_approvals'),
    resolveApproval: (id, approved, confirmCode) =>
      tauriInvoke('resolve_approval', { id, approved, confirmCode }),
    validateUrl: (url) => tauriInvoke('validate_url', { url }),

    runWatchtower: (checkBreaches, includeArchived = false) =>
      tauriInvoke('run_watchtower', { checkBreaches, includeArchived }),
    dismissWatchtowerAlert: (dismissalId, dismiss) =>
      tauriInvoke('dismiss_watchtower_alert', { dismissalId, dismiss }),

    generateSecret: (request, domain, recordInHistory = true) =>
      tauriInvoke('generate_secret', { request, domain, recordInHistory }),
    measureSecretStrength: (secret) => tauriInvoke('measure_secret_strength', { secret }),
    listGeneratorHistory: (limit) => tauriInvoke('list_generator_history', { limit }),
    revealGeneratorHistoryEntry: (id) =>
      tauriInvoke('reveal_generator_history_entry', { id }),
    copyGeneratorHistoryEntry: (id) =>
      tauriInvoke('copy_generator_history_entry', { id }),
    copyGeneratedSecret: (secret) => tauriInvoke('copy_generated_secret', { secret }),
    clearGeneratorHistory: () => tauriInvoke('clear_generator_history'),

    previewImport: (input) => tauriInvoke('preview_import', { input }),
    commitImport: (previewId, defaultPolicy, overrides, newVaultPersonal, continueOnItemError) =>
      tauriInvoke('commit_import', {
        previewId,
        defaultPolicy,
        overrides,
        newVaultPersonal,
        continueOnItemError,
      }),
    cancelImport: (previewId) => tauriInvoke('cancel_import', { previewId }),
    inspectDernBackup: (dataB64) => tauriInvoke('inspect_dern_backup', { dataB64 }),
    exportDernBackup: (reauth, backupPassword) =>
      tauriInvoke('export_dern_backup', { reauth, backupPassword }),
    restoreDernBackup: (backupPassword, defaultPolicy, newVaultPersonal, dataB64) =>
      tauriInvoke('restore_dern_backup', {
        dataB64,
        backupPassword,
        defaultPolicy,
        newVaultPersonal,
      }),

    startOauthSignIn: (handle, plcUrl, pdsUrl) =>
      tauriInvoke('start_oauth_sign_in', { handle, plcUrl, pdsUrl }),
    signInStatus: (sessionId) => tauriInvoke('sign_in_status', { sessionId }),
    submitOauthCallback: (sessionId, callbackUrl) =>
      tauriInvoke('submit_oauth_callback', { sessionId, callbackUrl }),
    cancelOauthSignIn: (sessionId) => tauriInvoke('cancel_oauth_sign_in', { sessionId }),
    openExternalUrl: (url) => tauriInvoke('open_external_url', { url }),
    openSavedFilesFolder: (folder) => tauriInvoke('open_saved_files_folder', { folder }),
    onboardingInitPasskey: (input) => tauriInvoke('onboarding_init_passkey', { input }),
    onboardingRecover: (input) => tauriInvoke('onboarding_recover', { input }),
    onboardingStartPairing: (input) => tauriInvoke('onboarding_start_pairing', { input }),
  };
}

let cachedApi: DesktopApi | null = null;

export function getDesktopApi(): DesktopApi {
  if (cachedApi) return cachedApi;
  cachedApi = isTauriRuntime() ? createTauriApi() : createPreviewHost();
  return cachedApi;
}
