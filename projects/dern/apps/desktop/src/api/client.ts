import type {
  AccountCheck,
  ApprovalRequest,
  AttachmentMeta,
  ClipboardStatus,
  CueEvalPreview,
  DesktopStatus,
  DeviceTree,
  EmergencyKitSummary,
  ItemConflict,
  ItemDetail,
  ItemSummary,
  ItemTypeSpec,
  ItemVersion,
  LockReason,
  MemberInfo,
  PairingSession,
  PutItemInput,
  RevealedField,
  RootAuthInput,
  SampleCueItemInput,
  TotpResult,
  UnlockInput,
  VaultConfig,
  VaultSummary,
} from '../types';
import { createPreviewHost } from './previewHost';

export interface DesktopApi {
  status(): Promise<DesktopStatus>;
  unlock(input: UnlockInput, profileDid?: string, idleTtlSecs?: number): Promise<DesktopStatus>;
  lockNow(reason?: LockReason): Promise<DesktopStatus>;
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
  downloadAttachment(
    vault: string,
    itemNameOrId: string,
    blobId: string,
    outputPath: string,
  ): Promise<AttachmentMeta>;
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
  startPairingSponsor(ticket?: string, rootAuth?: RootAuthInput): Promise<PairingSession>;
  startPairingJoiner(deviceName: string, kind: string, ticket?: string): Promise<PairingSession>;
  pairingStatus(sessionId: string): Promise<PairingSession>;
  respondPairing(sessionId: string, approved: boolean): Promise<PairingSession>;

  listMembers(vault: string): Promise<MemberInfo[]>;
  checkAccount(handleOrDid: string): Promise<AccountCheck>;
  confirmAccount(did: string, fingerprint: string): Promise<AccountCheck>;
  shareVault(vault: string, did: string, role: string, ttlSecs?: number): Promise<string>;
  unshareVault(vault: string, did: string): Promise<number>;
  sweepVault(vault: string): Promise<string[]>;
  rotateVault(vault: string): Promise<number>;

  exportEmergencyKitPdf(
    handle?: string,
    outputPath?: string,
    secretKeyFile?: string,
  ): Promise<EmergencyKitSummary>;

  listApprovals(): Promise<ApprovalRequest[]>;
  resolveApproval(id: string, approved: boolean, confirmCode?: string): Promise<ApprovalRequest>;
  validateUrl(url: string): Promise<string>;
}

interface TauriInternals {
  invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T>;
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

export function createTauriApi(): DesktopApi {
  return {
    status: () => tauriInvoke('status'),
    unlock: (input, profileDid, idleTtlSecs) =>
      tauriInvoke('unlock', { input, profileDid, idleTtlSecs }),
    lockNow: (reason) => tauriInvoke('lock_now', { reason }),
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
    downloadAttachment: (vault, itemNameOrId, blobId, outputPath) =>
      tauriInvoke('download_attachment', {
        vault,
        itemNameOrId,
        blobId,
        outputPath,
      }),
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
    startPairingSponsor: (ticket, rootAuth) =>
      tauriInvoke('start_pairing_sponsor', { ticket, rootAuth }),
    startPairingJoiner: (deviceName, kind, ticket) =>
      tauriInvoke('start_pairing_joiner', { deviceName, kind, ticket }),
    pairingStatus: (sessionId) => tauriInvoke('pairing_status', { sessionId }),
    respondPairing: (sessionId, approved) =>
      tauriInvoke('respond_pairing', { sessionId, approved }),

    listMembers: (vault) => tauriInvoke('list_members', { vault }),
    checkAccount: (handleOrDid) => tauriInvoke('check_account', { handleOrDid }),
    confirmAccount: (did, fingerprint) => tauriInvoke('confirm_account', { did, fingerprint }),
    shareVault: (vault, did, role, ttlSecs) =>
      tauriInvoke('share_vault', { vault, did, role, ttlSecs }),
    unshareVault: (vault, did) => tauriInvoke('unshare_vault', { vault, did }),
    sweepVault: (vault) => tauriInvoke('sweep_vault', { vault }),
    rotateVault: (vault) => tauriInvoke('rotate_vault', { vault }),

    exportEmergencyKitPdf: (handle, outputPath, secretKeyFile) =>
      tauriInvoke('export_emergency_kit_pdf', { handle, outputPath, secretKeyFile }),

    listApprovals: () => tauriInvoke('list_approvals'),
    resolveApproval: (id, approved, confirmCode) =>
      tauriInvoke('resolve_approval', { id, approved, confirmCode }),
    validateUrl: (url) => tauriInvoke('validate_url', { url }),
  };
}

let cachedApi: DesktopApi | null = null;

export function getDesktopApi(): DesktopApi {
  if (cachedApi) return cachedApi;
  cachedApi = isTauriRuntime() ? createTauriApi() : createPreviewHost();
  return cachedApi;
}
