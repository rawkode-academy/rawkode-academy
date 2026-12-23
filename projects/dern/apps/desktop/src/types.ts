export type LockReason =
  | 'manual'
  | 'idleTimeout'
  | 'sleepJump'
  | 'osSleep'
  | 'osScreenLock'
  | 'shutdown';

export type ProtectorKind =
  | 'passphrase'
  | 'touchId'
  | 'windowsDpapi'
  | 'secretService'
  | 'fido2';

export interface ProfileSummary {
  did: string;
  label: string;
  handle: string | null;
  state: string;
  deviceId: string | null;
  active: boolean;
  hasSession: boolean;
}

export interface DesktopStatus {
  unlocked: boolean;
  activeDid: string | null;
  activeLabel: string | null;
  profileCount: number;
  profiles: ProfileSummary[];
  idleTtlSecs: number;
  idleRemainingSecs: number | null;
  lastLockReason: LockReason | null;
  pairedNmhSessions: number;
  availableProtectors: ProtectorKind[];
  clipboardClearSecs: number;
  pendingAuthCount: number;
  socketPath: string;
  keyringExists: boolean;
  sealedScheme: string | null;
}

export type UnlockInput =
  | { kind: 'passphrase'; passphrase: string }
  | { kind: 'systemProtector'; protector: ProtectorKind };

export interface VaultSummary {
  vault: string;
  name: string;
  epoch: number;
  role: string | null;
  itemCount: number;
  trashedCount: number;
  archivedCount: number;
  conflictCount: number;
  expiredGrantCount: number;
  revocationAlertCount: number;
  hasConfig: boolean;
  warnings: string[];
}

export interface ItemSummary {
  vault: string;
  vaultName: string;
  itemId: string;
  name: string;
  kind: string;
  tags: string[];
  urls: string[];
  favorite: boolean;
  archived: boolean;
  trashed: boolean;
  hasTotp: boolean;
  hasPasskey: boolean;
  needsRotation: boolean;
  attachmentCount: number;
  conflictCount: number;
  updatedAt: number;
  createdAt: number;
  deletedAt: number | null;
  score: number | null;
}

export type UrlMatchMode = 'domain' | 'host' | 'exact' | 'startsWith' | 'never';

export interface UrlBinding {
  url: string;
  mode: UrlMatchMode;
  label?: string | null;
}

export type CustomFieldKind =
  | 'concealed'
  | 'text'
  | 'url'
  | 'email'
  | 'totp'
  | 'date'
  | 'monthYear'
  | 'phone'
  | 'address'
  | 'reference';

export interface ItemField {
  key: string;
  value: string | null;
  maskedPreview: string | null;
  secret: boolean;
  derived: boolean;
  multiline: boolean;
  required: boolean;
  hint: string | null;
  hasValue: boolean;
  valueLen: number;
}

export interface CustomField {
  label: string;
  value: string | null;
  maskedPreview: string | null;
  kind: CustomFieldKind;
  secret: boolean;
  hasValue: boolean;
  valueLen: number;
}

export interface CustomSection {
  title: string;
  fields: CustomField[];
}

export interface PasskeySummary {
  rpId: string;
  rpName: string | null;
  userName: string;
  userDisplayName: string | null;
  credentialIdB64: string;
  algorithm: string;
  signCount: number;
  backupEligible: boolean;
  backedUp: boolean;
  createdAt: number;
  updatedAt: number;
}

export interface AttachmentMeta {
  blobId: string;
  filename: string;
  mimeType: string;
  sizeBytes: number;
  sha256Prefix: string;
}

/** An attachment the backend saved into Dern's private downloads directory. */
export interface SavedAttachment {
  attachment: AttachmentMeta;
  savedPath: string;
}

/** A Dern-owned folder where the backend saves files for the user. */
export type SavedFilesFolder = 'downloads' | 'backups';

export interface TotpResult {
  code: string;
  period: number;
  remaining: number;
}

export interface ItemDetail {
  vault: string;
  vaultName: string;
  itemId: string;
  name: string;
  kind: string;
  version: number;
  fields: ItemField[];
  derivedFields: ItemField[];
  notes: string | null;
  tags: string[];
  favorite: boolean;
  archived: boolean;
  trashed: boolean;
  needsRotation: boolean;
  urls: UrlBinding[];
  sections: CustomSection[];
  passkeys: PasskeySummary[];
  attachments: AttachmentMeta[];
  liveTotp: TotpResult | null;
  hasConflicts: boolean;
  createdAt: number;
  updatedAt: number;
  deletedAt: number | null;
}

export interface RevealedField {
  vault: string;
  itemId: string;
  scope: string;
  key: string;
  value: string;
}

export interface FieldDiff {
  key: string;
  change: 'added' | 'removed' | 'modified';
  secret: boolean;
  oldPreview: string | null;
  newPreview: string | null;
}

export interface ItemVersion {
  version: number;
  epoch: number;
  digestHex: string;
  authorDid: string;
  authorDevice: string;
  createdAt: number;
  name: string;
  kind: string;
  archived: boolean;
  trashed: boolean;
  favorite: boolean;
  diffs: FieldDiff[];
}

export interface ConflictBranch {
  digestHex: string;
  version: number;
  epoch: number;
  authorDid: string;
  authorDevice: string;
  createdAt: number;
  name: string;
  kind: string;
  fields: ItemField[];
  notes: string | null;
  isWinner: boolean;
}

export interface ItemConflict {
  vault: string;
  itemId: string;
  itemName: string;
  winner: ConflictBranch;
  branches: ConflictBranch[];
}

export interface FieldSpec {
  key: string;
  required: boolean;
  secret: boolean;
  multiline: boolean;
  hint: string | null;
}

export interface ItemTypeSpec {
  kind: string;
  description: string;
  fields: FieldSpec[];
  open: boolean;
}

export interface PutCustomFieldInput {
  label: string;
  value: string;
  kind: CustomFieldKind;
  /** The masked field left untouched, by its place in the edited version. */
  preservedFrom?: { section: number; field: number };
}

export interface PutSectionInput {
  title: string;
  fields: PutCustomFieldInput[];
}

export interface PutItemInput {
  /** The item being edited and the version shown; absent for a new item. */
  replaces?: { itemId: string; version: number };
  vault: string;
  name: string;
  kind: string;
  fields: Record<string, string>;
  notes: string | null;
  tags: string[];
  favorite: boolean;
  archived: boolean;
  urls: UrlBinding[];
  sections: PutSectionInput[];
}

export interface ConfigFileDiff {
  path: string;
  status: 'added' | 'removed' | 'modified' | 'unchanged';
  localContent: string | null;
  remoteContent: string | null;
}

export interface VaultConfig {
  vault: string;
  vaultName: string;
  remoteVersion: number;
  pulledVersion: number | null;
  files: Record<string, string>;
  diffs: ConfigFileDiff[];
}

export interface CueEvalPreview {
  valid: boolean;
  errors: string[];
  warnings: string[];
  evaluatedItems: Record<string, Record<string, unknown>>;
  envVars: Record<string, string>;
}

export interface SampleCueItemInput {
  name: string;
  kind: string;
  fields: Record<string, string>;
}

export interface MemberInfo {
  did: string;
  role: 'owner' | 'writer' | 'reader' | string;
  expiresAt: number | null;
  expired: boolean;
  confirmed: boolean;
  fingerprint: string | null;
  isSelf: boolean;
}

export interface AccountCheck {
  did: string;
  fingerprint: string;
  confirmed: boolean;
}

export interface DeviceTreeNode {
  deviceId: string;
  name: string;
  kind: 'full' | 'machine' | string;
  issuer: string | null;
  isCurrentDevice: boolean;
  revoked: boolean;
  children: string[];
  cascadeRevokeIds: string[];
  wouldRevokeSelf: boolean;
}

export interface DeviceTree {
  did: string;
  rootFingerprint: string;
  nodes: DeviceTreeNode[];
  revokedIds: string[];
}

export type RootAuthInput = {kind: 'passkey'};

/**
 * Fresh proof that the user is present. An OS protector (Secret Service,
 * DPAPI, Keychain) is never one: type the keyring passphrase or verify with
 * the account's hardware security key.
 */
export type ReauthInput = {kind: 'passphrase'; passphrase: string} | {kind: 'hardwareKey'};

export interface PairingSession {
  sessionId: string;
  mode: 'sponsor' | 'joiner' | string;
  state: string;
  ticket: string | null;
  qrSvg: string | null;
  sasCode: string | null;
  peerDeviceName: string | null;
  peerDeviceKind: string | null;
  peerDeviceId: string | null;
  error: string | null;
}

export interface ClipboardStatus {
  active: boolean;
  remainingSecs: number;
  generation: number;
}

export type ApprovalKind =
  | 'nmhPairing'
  | 'createPasskey'
  | 'assertPasskey'
  | 'cliUnlock'
  | 'sshSign';

export interface ApprovalRequest {
  id: string;
  kind: ApprovalKind;
  summary: string;
  origin: string | null;
  rpId: string | null;
  userName: string | null;
  vault: string | null;
  item: string | null;
  sasCode: string | null;
  peerProcess: string | null;
  peerPid: number | null;
  keyId: string | null;
  sshNamespace: string | null;
  uvRequired: boolean;
  createdAt: number;
  status: 'pending' | 'approved' | 'denied';
}

export type WatchtowerSeverity = 'info' | 'low' | 'medium' | 'high' | 'critical';

export type WatchtowerCategory =
  | 'breachedPassword'
  | 'weakPassword'
  | 'reusedPassword'
  | 'insecureUrl'
  | 'missingTwoFactor'
  | 'passkeyAvailable'
  | 'needsRotation'
  | 'expiredDocument'
  | 'expiringDocument'
  | 'expiredVaultGrant'
  | 'revokedDeviceAlert'
  | 'unconfirmedMember'
  | 'oauthExpiring';

export interface WatchtowerSummary {
  overallScore: number;
  totalItemsAudited: number;
  totalPasswordsAudited: number;
  breachedPasswords: number;
  hibpUnavailable: boolean;
  weakPasswords: number;
  reusedPasswords: number;
  insecureUrls: number;
  missingTwoFactor: number;
  passkeyUpgrades: number;
  needsRotation: number;
  expiredOrExpiringDocuments: number;
  expiredVaultGrants: number;
  revocationAlerts: number;
  unconfirmedMembers: number;
  expiringOauthSessions: number;
  dismissedCount: number;
}

export interface WatchtowerRelatedItem {
  vault: string;
  vaultName: string;
  itemId: string;
  itemName: string;
}

export interface WatchtowerFinding {
  dismissalId: string;
  category: WatchtowerCategory;
  severity: WatchtowerSeverity;
  title: string;
  detail: string;
  recommendation: string;
  vault: string | null;
  vaultName: string | null;
  itemId: string | null;
  itemName: string | null;
  itemKind: string | null;
  maskedHint: string | null;
  subjectDid: string | null;
  serviceDomain: string | null;
  documentationUrl: string | null;
  breachCount: number | null;
  expiresAt: number | null;
  reuseGroup: number | null;
  relatedItems: WatchtowerRelatedItem[];
}

export interface WatchtowerReport {
  auditedAt: number;
  summary: WatchtowerSummary;
  findings: WatchtowerFinding[];
  dismissedFindings: WatchtowerFinding[];
  warnings: string[];
}

export type GeneratorInput =
  | {
      kind: 'password';
      length: number;
      uppercase: boolean;
      lowercase: boolean;
      digits: boolean;
      symbols: boolean;
      excludeAmbiguous: boolean;
      customCharset?: string | null;
    }
  | {
      kind: 'passphrase';
      words: number;
      separator: string;
      caseStyle: 'lower' | 'title' | 'upper' | 'randomWord';
      includeNumber: boolean;
      includeSymbol: boolean;
    }
  | {
      kind: 'pin';
      length: number;
      avoidTrivial: boolean;
    }
  | {
      kind: 'apiToken';
      format: 'hex' | 'base64Url' | 'uuidV4';
      byteLen: number;
      prefix?: string | null;
    }
  | {
      kind: 'sshKey';
      comment: string;
      algorithm?: 'ssh-ed25519' | 'ssh-mldsa44-ed25519' | 'ssh-rsa' | string;
    };

export interface GeneratorStrength {
  theoreticalBits: number;
  shannonBits: number;
  effectiveBits: number;
  level: 'weak' | 'fair' | 'good' | 'strong';
  poolSize: number;
}

export interface GeneratedSecret {
  historyId: string | null;
  kind: 'password' | 'passphrase' | 'pin' | 'apiToken' | 'sshKey' | string;
  value: string;
  publicValue: string | null;
  fingerprint: string | null;
  strength: GeneratorStrength;
}

export interface GeneratorHistorySummary {
  id: string;
  kind: string;
  maskedPreview: string;
  valueLen: number;
  domain: string | null;
  createdAt: number;
}

export interface RevealedGeneratorEntry {
  id: string;
  kind: string;
  value: string;
  domain: string | null;
  createdAt: number;
}

export type ImportFormat =
  | 'onePux'
  | 'onePasswordCsv'
  | 'bitwardenJson'
  | 'bitwardenCsv'
  | 'kdbx'
  | 'applePasswordsCsv'
  | 'chromeCsv'
  | 'edgeCsv'
  | 'firefoxCsv'
  | 'browserCsv'
  | 'dotEnv'
  | 'jsonSecrets'
  | 'fidoCxf'
  | 'dernBackup';

export type ImportConflictPolicy = 'skip' | 'merge' | 'rename' | 'overwrite';

export interface ImportPreviewInput {
  format: ImportFormat;
  dataB64?: string | null;
  password?: string | null;
  keyfileB64?: string | null;
  vaultName?: string | null;
  itemName?: string | null;
  smartSplit?: boolean | null;
  /** Where each source vault goes; empty until the user has chosen. */
  destinations?: ImportDestinationInput[];
}

export interface ImportDestinationInput {
  sourceVault: string;
  /** Reference of the existing vault to use, or null for a new vault. */
  existingVault: string | null;
}

export interface ImportPlannedVault {
  name: string;
  itemCount: number;
  attachmentCount: number;
  passkeyCount: number;
  typeCounts: Record<string, number>;
  requiredCoreTypes: string[];
}

export interface ImportConflict {
  vaultName: string;
  itemIndex: number;
  importedName: string;
  importedKind: string;
  existingItemId: string;
  existingName: string;
  reason: 'sameName' | 'sameCredentialId' | 'sameUrlAndUsername' | string;
  suggestedPolicy: ImportConflictPolicy;
}

export interface ImportWarning {
  vaultName: string | null;
  itemName: string | null;
  code: string;
  message: string;
}

export interface ImportItemPreview {
  vaultName: string;
  itemIndex: number;
  name: string;
  kind: string;
  tags: string[];
  hasTotp: boolean;
  passkeyCount: number;
  attachmentCount: number;
}

export interface ImportPreview {
  previewId: string;
  source: string;
  /** The file is another password manager's export: ask where it goes. */
  asksDestination: boolean;
  /** The vaults in the file, before any destination is applied. */
  sourceVaults: Array<{ name: string; itemCount: number; previousVault: string | null }>;
  /** The account's own unshared vaults, which the import can go into. */
  targetVaults: Array<{ vault: string; name: string }>;
  plannedVaults: ImportPlannedVault[];
  totalItems: number;
  totalAttachments: number;
  totalAttachmentBytes: number;
  totalPasskeys: number;
  typeBreakdown: Record<string, number>;
  conflicts: ImportConflict[];
  warnings: ImportWarning[];
  items: ImportItemPreview[];
  securityReminder: string;
}

export interface ImportOverrideInput {
  vaultName: string;
  itemName: string;
  policy: ImportConflictPolicy;
}

export interface ImportApplyReport {
  createdVaults: string[];
  writtenItems: number;
  skippedItems: number;
  mergedItems: number;
  uploadedAttachments: number;
  importedPasskeys: number;
  warnings: ImportWarning[];
}

export interface BackupHeader {
  format: string;
  version: number;
  createdAt: number;
  accountDid: string | null;
  kdf: string;
  mCost: number;
  tCost: number;
  pCost: number;
  cipher: string;
}

export interface BackupExportSummary {
  did: string;
  createdAt: number;
  /** Where the backend saved the archive; the archive itself never reaches the WebView. */
  savedPath: string;
  sizeBytes: number;
  vaultCount: number;
  itemCount: number;
  attachmentCount: number;
  /** Problems found while reading the vaults: the archive may lack items. */
  warnings: ImportWarning[];
}

export interface SignInSession {
  sessionId: string;
  handle: string;
  did: string | null;
  pds: string | null;
  authUrl: string | null;
  state: 'awaitingCallback' | 'authenticated' | 'failed' | 'cancelled' | string;
  accountExists: boolean | null;
  rootFingerprint: string | null;
  activeDeviceCount: number | null;
  error: string | null;
}

export interface OnboardingInitInput {
  signInSessionId: string;
  deviceName: string;
  keyringPassphrase: string;
}

export interface OnboardingInitResult {
  status: DesktopStatus;
  trustAnchor: string;
}

export type OnboardingRecoverInput = OnboardingInitInput;

export interface OnboardingRecoverResult {
  status: DesktopStatus;
  failedVaults: string[];
}

export interface OnboardingPairInput {
  signInSessionId: string;
  deviceName: string;
  keyringPassphrase: string;
  ticket?: string;
}

