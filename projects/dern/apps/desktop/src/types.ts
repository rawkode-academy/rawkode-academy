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
  | 'windowsHello'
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
  preserveIfEmpty?: boolean;
}

export interface PutSectionInput {
  title: string;
  fields: PutCustomFieldInput[];
}

export interface PutItemInput {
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
  keepAttachmentBlobIds?: string[];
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

export type RootAuthInput =
  | { kind: 'recoveryKit'; kit: string }
  | { kind: 'twoSkd'; masterPassword: string; secretKey: string };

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

export interface EmergencyKitSummary {
  did: string;
  handle: string;
  rootFingerprint: string;
  savedPath: string | null;
  sizeBytes: number;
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
