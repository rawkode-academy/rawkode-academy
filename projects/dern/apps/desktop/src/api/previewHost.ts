import type {
  AccountCheck,
  ApprovalRequest,
  AttachmentMeta,
  BackupExportSummary,
  BackupHeader,
  ClipboardStatus,
  ConfigFileDiff,
  CueEvalPreview,
  DesktopStatus,
  DeviceTree,
  DeviceTreeNode,
  GeneratedSecret,
  GeneratorHistorySummary,
  GeneratorInput,
  GeneratorStrength,
  ImportApplyReport,
  ImportConflict,
  ImportConflictPolicy,
  ImportOverrideInput,
  ImportPreview,
  ImportPreviewInput,
  ItemConflict,
  ItemDetail,
  ItemField,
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
  ProfileSummary,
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
  WatchtowerFinding,
  WatchtowerReport,
} from '../types';
import type { DesktopApi } from './client';
import { runSpotlightFilter } from '../utils/fuzzy';

function randomPreviewId(prefix: string): string {
  const buf = new Uint8Array(6);
  globalThis.crypto.getRandomValues(buf);
  const hex = Array.from(buf, (b) => b.toString(16).padStart(2, '0')).join('');
  return `${prefix}-${hex}`;
}

function randomIndex(maxExclusive: number): number {
  const limit = Math.floor(0x1_0000_0000 / maxExclusive) * maxExclusive;
  const buf = new Uint32Array(1);
  while (true) {
    globalThis.crypto.getRandomValues(buf);
    const val = buf[0] ?? 0;
    if (val < limit) return val % maxExclusive;
  }
}

const PREVIEW_EFF_WORDS = [
  'acorn', 'amber', 'anchor', 'apple', 'arctic', 'aspen', 'atlas', 'aurora',
  'badge', 'bamboo', 'beacon', 'berry', 'bison', 'bloom', 'breeze', 'bridge',
  'brook', 'canyon', 'cedar', 'cipher', 'cloud', 'clover', 'cobalt', 'comet',
  'coral', 'crane', 'creek', 'crest', 'cypress', 'dawn', 'delta', 'dune',
  'eagle', 'echo', 'ember', 'emerald', 'falcon', 'fern', 'fjord', 'flame',
  'flint', 'forest', 'frost', 'galaxy', 'garden', 'glacier', 'granite', 'grove',
  'harbor', 'haven', 'hazel', 'horizon', 'indigo', 'island', 'ivory', 'jasper',
  'juniper', 'kayak', 'kestrel', 'lagoon', 'lantern', 'larch', 'laurel', 'lemon',
  'lichen', 'linden', 'lotus', 'lunar', 'maple', 'marble', 'meadow', 'mesa',
  'meteor', 'mist', 'monarch', 'moss', 'nebula', 'nectar', 'north', 'oak',
  'oasis', 'obsidian', 'ocean', 'olive', 'onyx', 'opal', 'orbit', 'orchid',
  'osprey', 'otter', 'palm', 'panther', 'pebble', 'pelican', 'pepper', 'petal',
  'phoenix', 'pine', 'planet', 'plume', 'poplar', 'prairie', 'prism', 'quartz',
  'quail', 'rain', 'raven', 'redwood', 'reef', 'ridge', 'river', 'robin',
  'rowan', 'ruby', 'saffron', 'sage', 'salmon', 'sand', 'sapphire', 'scarlet',
  'sequoia', 'shadow', 'shell', 'sierra', 'silver', 'sky', 'slate', 'snow',
  'solar', 'sparrow', 'spruce', 'star', 'stone', 'storm', 'stream', 'summit',
  'sunlit', 'swift', 'thistle', 'thunder', 'tiger', 'timber', 'topaz', 'trail',
  'tundra', 'tulip', 'umber', 'valley', 'velvet', 'vernal', 'violet', 'walnut',
  'wave', 'whisper', 'willow', 'wind', 'winter', 'wren', 'zenith', 'zephyr',
];

function measurePreviewStrength(secret: string): GeneratorStrength {
  const chars = Array.from(secret);
  if (chars.length === 0) {
    return { theoreticalBits: 0, shannonBits: 0, effectiveBits: 0, level: 'weak', poolSize: 0 };
  }
  const hasLower = chars.some((c) => c >= 'a' && c <= 'z');
  const hasUpper = chars.some((c) => c >= 'A' && c <= 'Z');
  const hasDigit = chars.some((c) => c >= '0' && c <= '9');
  const hasSymbol = chars.some((c) => !/[a-zA-Z0-9]/.test(c));
  let poolSize = 0;
  if (hasLower) poolSize += 26;
  if (hasUpper) poolSize += 26;
  if (hasDigit) poolSize += 10;
  if (hasSymbol) poolSize += 32;
  const theoreticalBits = poolSize > 1 ? chars.length * Math.log2(poolSize) : 0;

  const counts = new Map<string, number>();
  for (const ch of chars) counts.set(ch, (counts.get(ch) ?? 0) + 1);
  let hPerChar = 0;
  for (const cnt of counts.values()) {
    const p = cnt / chars.length;
    hPerChar -= p * Math.log2(p);
  }
  const shannonBits = Math.max(0, hPerChar * chars.length);
  const lower = secret.toLowerCase();
  const weakPattern =
    lower.includes('password') ||
    lower.includes('qwerty') ||
    lower.includes('1234') ||
    /(.)\1{2,}/.test(secret);
  const diversity = counts.size / chars.length;
  const effectiveBits = weakPattern
    ? Math.min(shannonBits, 32)
    : Math.max(shannonBits, theoreticalBits * (0.45 + 0.55 * Math.sqrt(diversity)));
  const level: GeneratorStrength['level'] =
    effectiveBits < 40 ? 'weak' : effectiveBits < 60 ? 'fair' : effectiveBits < 80 ? 'good' : 'strong';
  return { theoreticalBits, shannonBits, effectiveBits, level, poolSize };
}

function decodeBase64ToText(b64: string): string {
  const bin = atob(b64.trim());
  const bytes = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
  return new TextDecoder().decode(bytes);
}

interface InternalItem {
  vault: string;
  vaultName: string;
  itemId: string;
  name: string;
  kind: string;
  version: number;
  fields: Record<string, string>;
  notes: string | null;
  tags: string[];
  favorite: boolean;
  archived: boolean;
  trashed: boolean;
  needsRotation: boolean;
  urls: Array<{ url: string; mode: 'domain' | 'host' | 'exact' | 'startsWith' | 'never'; label?: string | null }>;
  sections: Array<{
    title: string;
    fields: Array<{ label: string; value: string; kind: 'concealed' | 'text' | 'url' | 'email' | 'totp' | 'date' | 'monthYear' | 'phone' | 'address' | 'reference' }>;
  }>;
  passkeys: Array<{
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
  }>;
  attachments: AttachmentMeta[];
  createdAt: number;
  updatedAt: number;
  deletedAt: number | null;
  history: Array<{
    version: number;
    epoch: number;
    digestHex: string;
    authorDid: string;
    authorDevice: string;
    createdAt: number;
    name: string;
    kind: string;
    fields: Record<string, string>;
    notes: string | null;
    tags: string[];
    archived: boolean;
    trashed: boolean;
    favorite: boolean;
  }>;
}

const SECRET_KEYS = new Set([
  'password',
  'passphrase',
  'secret',
  'value',
  'key',
  'totp',
  'privatekey',
  'cvc',
  'pin',
  'seedphrase',
  'adminpassword',
  'licensekey',
  'accountnumber',
  'iban',
  'sshkey',
]);

function isSecretKey(kind: string, key: string): boolean {
  const k = key.toLowerCase();
  if (SECRET_KEYS.has(k)) return true;
  if (k === 'number' && ['#CreditCard', '#Passport', '#DrivingLicence'].includes(kind)) return true;
  return kind === '#Env';
}

const CORE_TYPES: ItemTypeSpec[] = [
  {
    kind: '#Login',
    description: 'A website or service login.',
    open: false,
    fields: [
      { key: 'username', required: false, secret: false, multiline: false, hint: null },
      { key: 'password', required: true, secret: true, multiline: false, hint: null },
      { key: 'url', required: false, secret: false, multiline: false, hint: 'https://...' },
      { key: 'totp', required: false, secret: true, multiline: false, hint: 'otpauth:// URI or base32' },
    ],
  },
  {
    kind: '#Database',
    description: 'Database credentials; the URL is derived.',
    open: false,
    fields: [
      { key: 'user', required: true, secret: false, multiline: false, hint: null },
      { key: 'password', required: true, secret: true, multiline: false, hint: null },
      { key: 'host', required: true, secret: false, multiline: false, hint: null },
      { key: 'port', required: false, secret: false, multiline: false, hint: 'defaults to 5432' },
      { key: 'name', required: true, secret: false, multiline: false, hint: null },
      { key: 'scheme', required: false, secret: false, multiline: false, hint: 'postgres | mysql | mongodb' },
    ],
  },
  {
    kind: '#Passkey',
    description: 'A WebAuthn / FIDO2 passkey.',
    open: false,
    fields: [
      { key: 'rpId', required: true, secret: false, multiline: false, hint: 'github.com' },
      { key: 'rpName', required: false, secret: false, multiline: false, hint: null },
      { key: 'userName', required: true, secret: false, multiline: false, hint: null },
      { key: 'credentialId', required: true, secret: false, multiline: false, hint: null },
      { key: 'privateKey', required: true, secret: true, multiline: false, hint: 'Hardware/Vault Protected' },
      { key: 'signCount', required: false, secret: false, multiline: false, hint: '0' },
    ],
  },
  {
    kind: '#ApiKey',
    description: 'An API key, optionally with its service and secret half.',
    open: false,
    fields: [
      { key: 'key', required: true, secret: true, multiline: false, hint: null },
      { key: 'secret', required: false, secret: true, multiline: false, hint: null },
      { key: 'service', required: false, secret: false, multiline: false, hint: null },
    ],
  },
  {
    kind: '#CreditCard',
    description: 'A payment card.',
    open: false,
    fields: [
      { key: 'holder', required: true, secret: false, multiline: false, hint: null },
      { key: 'number', required: true, secret: true, multiline: false, hint: null },
      { key: 'expiry', required: true, secret: false, multiline: false, hint: 'MM/YY' },
      { key: 'cvc', required: true, secret: true, multiline: false, hint: '3 or 4 digits' },
      { key: 'pin', required: false, secret: true, multiline: false, hint: '4 to 8 digits' },
    ],
  },
  {
    kind: '#SshKey',
    description: 'An SSH key pair.',
    open: false,
    fields: [
      { key: 'privateKey', required: true, secret: true, multiline: true, hint: 'BEGIN OPENSSH PRIVATE KEY' },
      { key: 'publicKey', required: false, secret: false, multiline: false, hint: 'ssh-mldsa44-ed25519, ssh-ed25519, or ecdsa-sha2-...' },
      { key: 'passphrase', required: false, secret: true, multiline: false, hint: null },
    ],
  },
  {
    kind: '#Secret',
    description: 'A single secret value.',
    open: false,
    fields: [{ key: 'value', required: true, secret: true, multiline: false, hint: null }],
  },
  {
    kind: '#Note',
    description: 'Free text.',
    open: false,
    fields: [{ key: 'text', required: true, secret: false, multiline: true, hint: null }],
  },
  {
    kind: '#Identity',
    description: 'A personal identity and address.',
    open: false,
    fields: [
      { key: 'firstName', required: true, secret: false, multiline: false, hint: null },
      { key: 'lastName', required: true, secret: false, multiline: false, hint: null },
      { key: 'email', required: false, secret: false, multiline: false, hint: null },
      { key: 'phone', required: false, secret: false, multiline: false, hint: null },
      { key: 'street', required: false, secret: false, multiline: false, hint: null },
      { key: 'city', required: false, secret: false, multiline: false, hint: null },
      { key: 'country', required: false, secret: false, multiline: false, hint: null },
    ],
  },
  {
    kind: '#Env',
    description: 'Environment variables, one per field.',
    open: true,
    fields: [],
  },
];

const SAMPLE_QR_SVG = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 180 180" width="180" height="180"><rect width="180" height="180" fill="#ffffff"/><rect x="16" y="16" width="42" height="42" fill="#0f172a"/><rect x="22" y="22" width="30" height="30" fill="#ffffff"/><rect x="28" y="28" width="18" height="18" fill="#0f172a"/><rect x="122" y="16" width="42" height="42" fill="#0f172a"/><rect x="128" y="22" width="30" height="30" fill="#ffffff"/><rect x="134" y="28" width="18" height="18" fill="#0f172a"/><rect x="16" y="122" width="42" height="42" fill="#0f172a"/><rect x="22" y="128" width="30" height="30" fill="#ffffff"/><rect x="28" y="128" width="18" height="18" fill="#0f172a"/><rect x="72" y="20" width="12" height="12" fill="#0f172a"/><rect x="92" y="20" width="16" height="12" fill="#0f172a"/><rect x="72" y="44" width="24" height="12" fill="#0f172a"/><rect x="24" y="74" width="24" height="12" fill="#0f172a"/><rect x="64" y="74" width="36" height="16" fill="#0f172a"/><rect x="114" y="74" width="44" height="14" fill="#0f172a"/><rect x="74" y="102" width="18" height="22" fill="#0f172a"/><rect x="108" y="106" width="28" height="16" fill="#0f172a"/><rect x="74" y="138" width="44" height="22" fill="#0f172a"/><rect x="132" y="134" width="28" height="28" fill="#0f172a"/></svg>`;

export interface PreviewHostOptions {
  keyringExists?: boolean;
  existingAccount?: boolean;
}

export function createPreviewHost(options: PreviewHostOptions = {}): DesktopApi {
  const now = Math.floor(Date.now() / 1000);
  let keyringExists = options.keyringExists ?? true;
  const existingAccount = options.existingAccount ?? false;
  let unlocked = false;
  let lastLockReason: LockReason | null = null;
  const lockListeners = new Set<(reason: LockReason) => void>();
  let activeDid = 'did:plc:personal001';
  let clipGeneration = 0;
  let clipActive = false;
  const signInSessions = new Map<string, SignInSession>();
  const onboardingPairingIds = new Set<string>();

  const watchtowerDismissals = new Set<string>();
  interface PreviewGeneratorEntry {
    id: string;
    kind: string;
    value: string;
    domain: string | null;
    createdAt: number;
  }
  const generatorHistory: PreviewGeneratorEntry[] = [];
  interface StagedPreviewBatch {
    source: string;
    parsedItems: Array<{
      vaultName: string;
      name: string;
      kind: string;
      fields: Record<string, string>;
      urls: Array<{ url: string; mode: 'domain' | 'host' | 'exact' | 'startsWith' | 'never'; label?: string | null }>;
      tags: string[];
      notes: string | null;
      hasTotp: boolean;
      passkeyCount: number;
      attachmentCount: number;
    }>;
    warnings: Array<{ vaultName: string | null; itemName: string | null; code: string; message: string }>;
    securityReminder: string;
  }
  const stagedImports = new Map<string, StagedPreviewBatch>();

  const profiles: ProfileSummary[] = [
    {
      did: 'did:plc:personal001',
      label: 'Personal',
      handle: 'alice.bsky.social',
      state: 'active',
      deviceId: 'dev-macbook-pro',
      active: true,
      hasSession: true,
    },
    {
      did: 'did:plc:work002',
      label: 'Work',
      handle: 'alice@rawkode.academy',
      state: 'active',
      deviceId: 'dev-macbook-pro',
      active: false,
      hasSession: true,
    },
    {
      did: 'did:plc:family003',
      label: 'Family',
      handle: 'family.dern.local',
      state: 'active',
      deviceId: 'dev-macbook-pro',
      active: false,
      hasSession: true,
    },
  ];

  const vaultsByDid: Record<string, VaultSummary[]> = {
    'did:plc:personal001': [
      {
        vault: 'at:space/did:plc:personal001/academy.rawkode.dern.vault/personal',
        name: 'Personal',
        epoch: 3,
        role: 'owner',
        itemCount: 3,
        trashedCount: 1,
        archivedCount: 0,
        conflictCount: 1,
        expiredGrantCount: 0,
        revocationAlertCount: 0,
        hasConfig: true,
        warnings: [],
      },
      {
        vault: 'at:space/did:plc:personal001/academy.rawkode.dern.vault/finance',
        name: 'Finance & ID',
        epoch: 1,
        role: 'owner',
        itemCount: 1,
        trashedCount: 0,
        archivedCount: 0,
        conflictCount: 0,
        expiredGrantCount: 0,
        revocationAlertCount: 0,
        hasConfig: true,
        warnings: [],
      },
    ],
    'did:plc:work002': [
      {
        vault: 'at:space/did:plc:work002/academy.rawkode.dern.vault/eng-prod',
        name: 'Engineering Prod',
        epoch: 7,
        role: 'owner',
        itemCount: 2,
        trashedCount: 0,
        archivedCount: 0,
        conflictCount: 0,
        expiredGrantCount: 1,
        revocationAlertCount: 0,
        hasConfig: true,
        warnings: [],
      },
    ],
    'did:plc:family003': [
      {
        vault: 'at:space/did:plc:family003/academy.rawkode.dern.vault/shared-home',
        name: 'Home & WiFi',
        epoch: 2,
        role: 'writer',
        itemCount: 1,
        trashedCount: 0,
        archivedCount: 0,
        conflictCount: 0,
        expiredGrantCount: 0,
        revocationAlertCount: 0,
        hasConfig: true,
        warnings: [],
      },
    ],
  };

  const items: InternalItem[] = [
    {
      vault: 'at:space/did:plc:personal001/academy.rawkode.dern.vault/personal',
      vaultName: 'Personal',
      itemId: 'item-github',
      name: 'GitHub',
      kind: '#Login',
      version: 2,
      fields: {
        username: 'alice@rawkode.academy',
        password: 'correct-horse-battery-staple-99!',
        url: 'https://github.com/login',
        totp: 'JBSWY3DPEHPK3PXP',
      },
      notes: 'Primary source hosting account with attached passkey and hardware TOTP.',
      tags: ['dev', 'critical'],
      favorite: true,
      archived: false,
      trashed: false,
      needsRotation: false,
      urls: [
        { url: 'https://github.com/login', mode: 'domain', label: 'Primary' },
        { url: 'https://gist.github.com', mode: 'host', label: 'Gist' },
      ],
      sections: [
        {
          title: 'Recovery',
          fields: [
            { label: 'Backup Token', value: 'gh-rec-4490-8812', kind: 'concealed' },
            { label: 'Support Email', value: 'sec@rawkode.academy', kind: 'email' },
          ],
        },
      ],
      passkeys: [
        {
          rpId: 'github.com',
          rpName: 'GitHub',
          userName: 'alice@rawkode.academy',
          userDisplayName: 'Alice',
          credentialIdB64: 'ZGVybi1wYXNza2V5LWdpdGh1Yi0wMQ',
          algorithm: 'ES256',
          signCount: 14,
          backupEligible: true,
          backedUp: true,
          createdAt: now - 86400 * 14,
          updatedAt: now - 3600,
        },
      ],
      attachments: [
        {
          blobId: 'blob-recovery-codes',
          filename: 'github-recovery-codes.txt',
          mimeType: 'text/plain',
          sizeBytes: 348,
          sha256Prefix: '9a7c210e8f4b3312',
        },
      ],
      createdAt: now - 86400 * 30,
      updatedAt: now - 3600,
      deletedAt: null,
      history: [
        {
          version: 1,
          epoch: 2,
          digestHex: 'a1b2c3d4e5f60708a1b2c3d4e5f60708a1b2c3d4e5f60708a1b2c3d4e5f60708',
          authorDid: 'did:plc:personal001',
          authorDevice: 'dev-phone-pixel',
          createdAt: now - 86400 * 30,
          name: 'GitHub',
          kind: '#Login',
          fields: {
            username: 'alice@rawkode.academy',
            password: 'old-initial-password',
            url: 'https://github.com/login',
          },
          notes: 'Initial import',
          tags: ['dev'],
          archived: false,
          trashed: false,
          favorite: false,
        },
        {
          version: 2,
          epoch: 3,
          digestHex: 'f9e8d7c6b5a40302f9e8d7c6b5a40302f9e8d7c6b5a40302f9e8d7c6b5a40302',
          authorDid: 'did:plc:personal001',
          authorDevice: 'dev-macbook-pro',
          createdAt: now - 3600,
          name: 'GitHub',
          kind: '#Login',
          fields: {
            username: 'alice@rawkode.academy',
            password: 'correct-horse-battery-staple-99!',
            url: 'https://github.com/login',
            totp: 'JBSWY3DPEHPK3PXP',
          },
          notes: 'Primary source hosting account with attached passkey and hardware TOTP.',
          tags: ['dev', 'critical'],
          archived: false,
          trashed: false,
          favorite: true,
        },
      ],
    },
    {
      vault: 'at:space/did:plc:personal001/academy.rawkode.dern.vault/personal',
      vaultName: 'Personal',
      itemId: 'item-db-main',
      name: 'Analytics Postgres',
      kind: '#Database',
      version: 1,
      fields: {
        user: 'analytics_rw',
        password: 'db-super-secret-password',
        host: 'db.internal.rawkode.academy',
        port: '5432',
        name: 'analytics_prod',
        scheme: 'postgres',
      },
      notes: 'Read-write production analytics replica.',
      tags: ['infra', 'postgres'],
      favorite: false,
      archived: false,
      trashed: false,
      needsRotation: true,
      urls: [],
      sections: [],
      passkeys: [],
      attachments: [],
      createdAt: now - 86400 * 7,
      updatedAt: now - 7200,
      deletedAt: null,
      history: [],
    },
    {
      vault: 'at:space/did:plc:personal001/academy.rawkode.dern.vault/personal',
      vaultName: 'Personal',
      itemId: 'item-ssh-prod',
      name: 'Bastion SSH Key',
      kind: '#SshKey',
      version: 1,
      fields: {
        privateKey: '-----BEGIN OPENSSH PRIVATE KEY-----\npreview-private-key-material\n-----END OPENSSH PRIVATE KEY-----',
        publicKey: 'ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIDernDesktopPreviewKey alice@dern',
        passphrase: 'ssh-passphrase-preview',
      },
      notes: 'SSH Agent hardware-gated identity.',
      tags: ['ssh', 'infra'],
      favorite: true,
      archived: false,
      trashed: false,
      needsRotation: false,
      urls: [],
      sections: [],
      passkeys: [],
      attachments: [],
      createdAt: now - 86400 * 12,
      updatedAt: now - 86400 * 2,
      deletedAt: null,
      history: [],
    },
    {
      vault: 'at:space/did:plc:personal001/academy.rawkode.dern.vault/personal',
      vaultName: 'Personal',
      itemId: 'item-legacy-trash',
      name: 'Old Staging Token',
      kind: '#ApiKey',
      version: 1,
      fields: {
        key: 'sk_test_legacy_token_001',
        service: 'Staging API',
      },
      notes: 'Deprecated token moved to Trash.',
      tags: ['staging'],
      favorite: false,
      archived: false,
      trashed: true,
      needsRotation: false,
      urls: [],
      sections: [],
      passkeys: [],
      attachments: [],
      createdAt: now - 86400 * 40,
      updatedAt: now - 86400,
      deletedAt: now - 86400,
      history: [],
    },
    {
      vault: 'at:space/did:plc:personal001/academy.rawkode.dern.vault/finance',
      vaultName: 'Finance & ID',
      itemId: 'item-corp-card',
      name: 'Corporate Visa',
      kind: '#CreditCard',
      version: 1,
      fields: {
        holder: 'Alice Rawkode',
        number: '4111 1111 1111 1111',
        expiry: '08/28',
        cvc: '734',
        pin: '4829',
      },
      notes: 'Cloud infrastructure billing card.',
      tags: ['finance', 'billing'],
      favorite: false,
      archived: false,
      trashed: false,
      needsRotation: false,
      urls: [{ url: 'https://dash.cloudflare.com', mode: 'domain', label: 'Billing' }],
      sections: [],
      passkeys: [],
      attachments: [],
      createdAt: now - 86400 * 10,
      updatedAt: now - 86400,
      deletedAt: null,
      history: [],
    },
    {
      vault: 'at:space/did:plc:work002/academy.rawkode.dern.vault/eng-prod',
      vaultName: 'Engineering Prod',
      itemId: 'item-cf-api',
      name: 'Cloudflare Deploy Token',
      kind: '#ApiKey',
      version: 1,
      fields: {
        key: 'cf_live_deploy_998877',
        secret: 'cf_secret_half_112233',
        service: 'Cloudflare Workers',
      },
      notes: 'Production deployment API token.',
      tags: ['work', 'cloudflare'],
      favorite: true,
      archived: false,
      trashed: false,
      needsRotation: false,
      urls: [{ url: 'https://dash.cloudflare.com', mode: 'domain', label: 'Dashboard' }],
      sections: [],
      passkeys: [],
      attachments: [],
      createdAt: now - 86400 * 5,
      updatedAt: now - 1800,
      deletedAt: null,
      history: [],
    },
    {
      vault: 'at:space/did:plc:work002/academy.rawkode.dern.vault/eng-prod',
      vaultName: 'Engineering Prod',
      itemId: 'item-work-db',
      name: 'Production Turso Primary',
      kind: '#Database',
      version: 1,
      fields: {
        user: 'prod_writer',
        password: 'turso-prod-password',
        host: 'turso-eu.rawkode.academy',
        port: '5432',
        name: 'platform_prod',
        scheme: 'postgres',
      },
      notes: null,
      tags: ['work', 'db'],
      favorite: false,
      archived: false,
      trashed: false,
      needsRotation: false,
      urls: [],
      sections: [],
      passkeys: [],
      attachments: [],
      createdAt: now - 86400 * 3,
      updatedAt: now - 5400,
      deletedAt: null,
      history: [],
    },
    {
      vault: 'at:space/did:plc:family003/academy.rawkode.dern.vault/shared-home',
      vaultName: 'Home & WiFi',
      itemId: 'item-home-wifi',
      name: 'Home Fiber Gateway',
      kind: '#Login',
      version: 1,
      fields: {
        username: 'admin',
        password: 'home-router-password',
        url: 'http://localhost:8080',
      },
      notes: 'Shared family router admin credentials.',
      tags: ['family', 'wifi'],
      favorite: false,
      archived: false,
      trashed: false,
      needsRotation: false,
      urls: [],
      sections: [],
      passkeys: [],
      attachments: [],
      createdAt: now - 86400 * 20,
      updatedAt: now - 86400 * 2,
      deletedAt: null,
      history: [],
    },
  ];

  const conflictsByVault: Record<string, ItemConflict[]> = {
    'at:space/did:plc:personal001/academy.rawkode.dern.vault/personal': [
      {
        vault: 'at:space/did:plc:personal001/academy.rawkode.dern.vault/personal',
        itemId: 'item-db-main',
        itemName: 'Analytics Postgres',
        winner: {
          digestHex: '1111111111111111111111111111111111111111111111111111111111111111',
          version: 1,
          epoch: 3,
          authorDid: 'did:plc:personal001',
          authorDevice: 'dev-macbook-pro',
          createdAt: now - 7200,
          name: 'Analytics Postgres',
          kind: '#Database',
          fields: [
            { key: 'user', value: 'analytics_rw', maskedPreview: null, secret: false, derived: false, multiline: false, required: true, hint: null, hasValue: true, valueLen: 12 },
            { key: 'password', value: null, maskedPreview: '••••••••••••', secret: true, derived: false, multiline: false, required: true, hint: null, hasValue: true, valueLen: 24 },
            { key: 'host', value: 'db.internal.rawkode.academy', maskedPreview: null, secret: false, derived: false, multiline: false, required: true, hint: null, hasValue: true, valueLen: 27 },
          ],
          notes: 'Updated host from MacBook Pro.',
          isWinner: true,
        },
        branches: [
          {
            digestHex: '2222222222222222222222222222222222222222222222222222222222222222',
            version: 1,
            epoch: 3,
            authorDid: 'did:plc:personal001',
            authorDevice: 'dev-phone-pixel',
            createdAt: now - 7100,
            name: 'Analytics Postgres',
            kind: '#Database',
            fields: [
              { key: 'user', value: 'analytics_rw', maskedPreview: null, secret: false, derived: false, multiline: false, required: true, hint: null, hasValue: true, valueLen: 12 },
              { key: 'password', value: null, maskedPreview: '••••••••••••', secret: true, derived: false, multiline: false, required: true, hint: null, hasValue: true, valueLen: 24 },
              { key: 'host', value: 'db-replica.internal.rawkode.academy', maskedPreview: null, secret: false, derived: false, multiline: false, required: true, hint: null, hasValue: true, valueLen: 35 },
            ],
            notes: 'Concurrent edit from Pixel.',
            isWinner: false,
          },
        ],
      },
    ],
  };

  const configsByVault: Record<string, { version: number; files: Record<string, string>; remote: Record<string, string> }> = {};
  const defaultFiles = (): Record<string, string> => ({
    'cue.mod/module.cue': 'module: "dern.local/vault@v0"\nlanguage: version: "v0.13.0"\n',
    'vault.cue': [
      'package vault',
      '',
      '// Items are injected as `items: "<name>": #Type & {...}`.',
      '#Wifi: {',
      '\tssid:     string & !=""',
      '\tpassword: string & !=""',
      '}',
      '',
      'env: {',
      '\tANALYTICS_DB_URL: items["Analytics Postgres"].url',
      '}',
    ].join('\n'),
    'types.cue': [
      'package vault',
      '',
      'import (',
      '\t"net"',
      '\t"strings"',
      ')',
      '',
      '#Login: {',
      '\tusername?: string',
      '\tpassword:  string & !=""',
      '\turl?:      string',
      '\ttotp?:     string',
      '}',
      '',
      '#Database: {',
      '\tuser:     string & !=""',
      '\tpassword: string & !=""',
      '\thost:     string & !=""',
      '\tport:     *"5432" | =~"^[0-9]{1,5}$"',
      '\tname:     string & !=""',
      '\tscheme:   *"postgres" | "mysql" | "mongodb"',
      '\tlet _u = strings.Replace(net.QueryEscape(user), "+", "%20", -1)',
      '\tlet _p = strings.Replace(net.QueryEscape(password), "+", "%20", -1)',
      '\tlet _h = strings.Replace(net.QueryEscape(host), "+", "%20", -1)',
      '\tlet _n = strings.Replace(net.QueryEscape(name), "+", "%20", -1)',
      '\turl:      "\\(scheme)://\\(_u):\\(_p)@\\(_h):\\(port)/\\(_n)"',
      '}',
    ].join('\n'),
  });

  const deviceNodes: DeviceTreeNode[] = [
    {
      deviceId: 'dev-macbook-pro',
      name: 'MacBook Pro (M4 Max)',
      kind: 'full',
      issuer: null,
      isCurrentDevice: true,
      revoked: false,
      children: ['dev-phone-pixel', 'dev-browser-ext'],
      cascadeRevokeIds: ['dev-phone-pixel', 'dev-ci-runner', 'dev-browser-ext'],
      wouldRevokeSelf: true,
    },
    {
      deviceId: 'dev-linux-workstation',
      name: 'Linux Workstation',
      kind: 'full',
      issuer: null,
      isCurrentDevice: false,
      revoked: false,
      children: [],
      cascadeRevokeIds: [],
      wouldRevokeSelf: false,
    },
    {
      deviceId: 'dev-phone-pixel',
      name: 'Pixel 9 Pro',
      kind: 'full',
      issuer: 'dev-macbook-pro',
      isCurrentDevice: false,
      revoked: false,
      children: ['dev-ci-runner'],
      cascadeRevokeIds: ['dev-ci-runner'],
      wouldRevokeSelf: false,
    },
    {
      deviceId: 'dev-browser-ext',
      name: 'Browser Extension Host',
      kind: 'full',
      issuer: 'dev-macbook-pro',
      isCurrentDevice: false,
      revoked: false,
      children: [],
      cascadeRevokeIds: [],
      wouldRevokeSelf: false,
    },
    {
      deviceId: 'dev-ci-runner',
      name: 'GitHub Actions Runner',
      kind: 'machine',
      issuer: 'dev-phone-pixel',
      isCurrentDevice: false,
      revoked: false,
      children: [],
      cascadeRevokeIds: [],
      wouldRevokeSelf: false,
    },
  ];

  const membersByVault: Record<string, MemberInfo[]> = {
    'at:space/did:plc:personal001/academy.rawkode.dern.vault/personal': [
      {
        did: 'did:plc:personal001',
        role: 'owner',
        expiresAt: null,
        expired: false,
        confirmed: true,
        fingerprint: '8f3c91a4d2b077e12a4b5c6d7e8f9a0b1c2d3e4f5a6b7c8d9e0f1a2b3c4d5e6f',
        isSelf: true,
      },
    ],
    'at:space/did:plc:work002/academy.rawkode.dern.vault/eng-prod': [
      {
        did: 'did:plc:work002',
        role: 'owner',
        expiresAt: null,
        expired: false,
        confirmed: true,
        fingerprint: '4e12ab99cc44dd1188aa77bb66cc55dd44ee33ff221100998877665544332211',
        isSelf: true,
      },
      {
        did: 'did:plc:contractor42',
        role: 'writer',
        expiresAt: now + 86400 * 3,
        expired: false,
        confirmed: true,
        fingerprint: '1a2b3c4d5e6f7a8b9c0d1e2f3a4b5c6d7e8f9a0b1c2d3e4f5a6b7c8d9e0f1a2b',
        isSelf: false,
      },
      {
        did: 'did:plc:expiredguest',
        role: 'reader',
        expiresAt: now - 1200,
        expired: true,
        confirmed: true,
        fingerprint: '99887766554433221100ffeeddccbbaa99887766554433221100ffeeddccbbaa',
        isSelf: false,
      },
    ],
  };

  const pairingSessions: Record<string, PairingSession> = {};

  const approvals: ApprovalRequest[] = [
    {
      id: 'auth-nmh-1',
      kind: 'nmhPairing',
      summary: 'Pair Chrome Browser Extension (dern-nmh) via 6-digit SAS',
      origin: 'chrome-extension://abcdefghijklmnopabcdefghijklmnop/',
      rpId: null,
      userName: null,
      vault: null,
      item: 'nmh-sess-01',
      sasCode: '482910',
      peerProcess: 'dern-nmh',
      peerPid: 48120,
      keyId: null,
      sshNamespace: null,
      uvRequired: true,
      createdAt: now - 45,
      status: 'pending',
    },
    {
      id: 'auth-pk-2',
      kind: 'assertPasskey',
      summary: 'Sign in with Passkey (UV=1) as alice@rawkode.academy on github.com',
      origin: 'https://github.com',
      rpId: 'github.com',
      userName: 'alice@rawkode.academy',
      vault: 'at:space/did:plc:personal001/academy.rawkode.dern.vault/personal',
      item: 'GitHub',
      sasCode: null,
      peerProcess: 'dern-nmh',
      peerPid: 48120,
      keyId: null,
      sshNamespace: null,
      uvRequired: true,
      createdAt: now - 18,
      status: 'pending',
    },
    {
      id: 'auth-ssh-3',
      kind: 'sshSign',
      summary: 'Sign git commit SSHSIG challenge with Bastion SSH Key',
      origin: null,
      rpId: null,
      userName: null,
      vault: 'at:space/did:plc:personal001/academy.rawkode.dern.vault/personal',
      item: 'Bastion SSH Key',
      sasCode: null,
      peerProcess: 'ssh-keygen',
      peerPid: 49012,
      keyId: 'SHA256:DernPreviewKeyFingerprint01',
      sshNamespace: 'git',
      uvRequired: true,
      createdAt: now - 8,
      status: 'pending',
    },
  ];

  function requireUnlocked(): void {
    if (!unlocked) {
      throw new Error('vault is locked');
    }
  }

  function toSummary(it: InternalItem): ItemSummary {
    const conflicts = conflictsByVault[it.vault]?.filter((c) => c.itemId === it.itemId) ?? [];
    return {
      vault: it.vault,
      vaultName: it.vaultName,
      itemId: it.itemId,
      name: it.name,
      kind: it.kind,
      tags: it.tags,
      urls: it.urls.map((u) => u.url),
      favorite: it.favorite,
      archived: it.archived,
      trashed: it.trashed,
      hasTotp: Boolean(it.fields.totp || it.sections.some((s) => s.fields.some((f) => f.kind === 'totp'))),
      hasPasskey: it.kind === '#Passkey' || it.passkeys.length > 0,
      needsRotation: it.needsRotation,
      attachmentCount: it.attachments.length,
      conflictCount: conflicts.length,
      updatedAt: it.updatedAt,
      createdAt: it.createdAt,
      deletedAt: it.deletedAt,
      score: null,
    };
  }

  function buildItemDetail(it: InternalItem): ItemDetail {
    const spec = CORE_TYPES.find((t) => t.kind === it.kind);
    const fields: ItemField[] = [];
    const seen = new Set<string>();
    for (const fs of spec?.fields ?? []) {
      const raw = it.fields[fs.key] ?? '';
      const secret = fs.secret || isSecretKey(it.kind, fs.key);
      seen.add(fs.key);
      fields.push({
        key: fs.key,
        value: !secret && raw ? raw : null,
        maskedPreview: secret && raw ? '••••••••••••' : null,
        secret,
        derived: false,
        multiline: fs.multiline,
        required: fs.required,
        hint: fs.hint,
        hasValue: raw.length > 0,
        valueLen: raw.length,
      });
    }
    for (const [k, raw] of Object.entries(it.fields)) {
      if (seen.has(k)) continue;
      const secret = isSecretKey(it.kind, k);
      fields.push({
        key: k,
        value: !secret && raw ? raw : null,
        maskedPreview: secret && raw ? '••••••••••••' : null,
        secret,
        derived: false,
        multiline: raw.includes('\n'),
        required: false,
        hint: null,
        hasValue: raw.length > 0,
        valueLen: raw.length,
      });
    }

    const derivedFields: ItemField[] = [];
    if (it.kind === '#Database') {
      const scheme = it.fields.scheme || 'postgres';
      const user = encodeURIComponent(it.fields.user || '');
      const host = it.fields.host || '';
      const port = it.fields.port || '5432';
      const dbName = encodeURIComponent(it.fields.name || '');
      const redactedUrl = `${scheme}://${user}:••••••••@${host}:${port}/${dbName}`;
      derivedFields.push({
        key: 'url',
        value: redactedUrl,
        maskedPreview: null,
        secret: false,
        derived: true,
        multiline: false,
        required: false,
        hint: 'Derived by CUE (#Database.url)',
        hasValue: true,
        valueLen: redactedUrl.length,
      });
    }

    const hasTotp = Boolean(it.fields.totp || it.sections.some((s) => s.fields.some((f) => f.kind === 'totp')));
    const nowSec = Math.floor(Date.now() / 1000);
    const liveTotp: TotpResult | null = hasTotp
      ? {
          code: String(100000 + ((Math.floor(nowSec / 30) * 7919) % 899999)).padStart(6, '0'),
          period: 30,
          remaining: 30 - (nowSec % 30),
        }
      : null;

    const conflicts = conflictsByVault[it.vault]?.filter((c) => c.itemId === it.itemId) ?? [];

    return {
      vault: it.vault,
      vaultName: it.vaultName,
      itemId: it.itemId,
      name: it.name,
      kind: it.kind,
      version: it.version,
      fields,
      derivedFields,
      notes: it.notes,
      tags: it.tags,
      favorite: it.favorite,
      archived: it.archived,
      trashed: it.trashed,
      needsRotation: it.needsRotation,
      urls: it.urls,
      sections: it.sections.map((sec) => ({
        title: sec.title,
        fields: sec.fields.map((f) => {
          const secFlag = f.kind === 'concealed' || f.kind === 'totp';
          return {
            label: f.label,
            value: !secFlag ? f.value : null,
            maskedPreview: secFlag && f.value ? '••••••••••••' : null,
            kind: f.kind,
            secret: secFlag,
            hasValue: f.value.length > 0,
            valueLen: f.value.length,
          };
        }),
      })),
      passkeys: it.passkeys,
      attachments: it.attachments,
      liveTotp,
      hasConflicts: conflicts.length > 0,
      createdAt: it.createdAt,
      updatedAt: it.updatedAt,
      deletedAt: it.deletedAt,
    };
  }

  function currentStatus(): DesktopStatus {
    const active = profiles.find((p) => p.did === activeDid);
    return {
      unlocked,
      activeDid: unlocked ? activeDid : null,
      activeLabel: unlocked ? (active?.label ?? null) : null,
      profileCount: unlocked ? profiles.length : 0,
      profiles: unlocked ? profiles.map((p) => ({ ...p, active: p.did === activeDid })) : [],
      idleTtlSecs: 900,
      idleRemainingSecs: unlocked ? 887 : null,
      lastLockReason,
      pairedNmhSessions: approvals.filter((a) => a.kind === 'nmhPairing' && a.status === 'approved').length,
      availableProtectors: ['passphrase', 'touchId', 'windowsDpapi', 'secretService', 'fido2'],
      clipboardClearSecs: 30,
      pendingAuthCount: approvals.filter((a) => a.status === 'pending').length,
      socketPath: '/tmp/dern-desktop-preview.sock',
      keyringExists,
      sealedScheme: keyringExists ? 'argon2id-xchacha20poly1305' : null,
    };
  }

  function findItem(vault: string, nameOrId: string): InternalItem {
    const found = items.find(
      (i) => i.vault === vault && (i.itemId === nameOrId || i.name === nameOrId),
    );
    if (!found) {
      throw new Error(`not found: item ${nameOrId}`);
    }
    return found;
  }

  return {
    async status() {
      return currentStatus();
    },
    async unlock(input: UnlockInput, profileDid?: string) {
      if (input.kind === 'passphrase' && !input.passphrase) {
        throw new Error('Passphrase cannot be empty');
      }
      if (profileDid) {
        activeDid = profileDid;
      }
      unlocked = true;
      lastLockReason = null;
      return currentStatus();
    },
    async lockNow(reason = 'manual') {
      unlocked = false;
      lastLockReason = reason;
      clipActive = false;
      stagedImports.clear();
      // Like the Rust backend, announce every lock, whoever started it.
      for (const listener of lockListeners) listener(reason);
      return currentStatus();
    },
    onLocked(handler: (reason: LockReason) => void) {
      lockListeners.add(handler);
      return () => {
        lockListeners.delete(handler);
      };
    },
    async touchActivity() {
      return currentStatus();
    },
    async switchProfile(did: string) {
      requireUnlocked();
      if (!profiles.some((p) => p.did === did)) {
        throw new Error(`profile ${did} not found`);
      }
      activeDid = did;
      return currentStatus();
    },

    async listVaults() {
      requireUnlocked();
      return vaultsByDid[activeDid] ?? [];
    },
    async createVault(name: string, _personal: boolean) {
      requireUnlocked();
      const slug = name.toLowerCase().replace(/[^a-z0-9]+/g, '-');
      const v: VaultSummary = {
        vault: `at:space/${activeDid}/academy.rawkode.dern.vault/${slug}`,
        name: name.trim(),
        epoch: 1,
        role: 'owner',
        itemCount: 0,
        trashedCount: 0,
        archivedCount: 0,
        conflictCount: 0,
        expiredGrantCount: 0,
        revocationAlertCount: 0,
        hasConfig: true,
        warnings: [],
      };
      vaultsByDid[activeDid] = [...(vaultsByDid[activeDid] ?? []), v];
      return v;
    },
    async joinVault(linkOrRef: string) {
      requireUnlocked();
      const vaultRef = linkOrRef.startsWith('dern://join/')
        ? linkOrRef.slice('dern://join/'.length).split('#')[0]
        : linkOrRef;
      const v: VaultSummary = {
        vault: vaultRef,
        name: 'Joined Shared Vault',
        epoch: 1,
        role: 'reader',
        itemCount: 0,
        trashedCount: 0,
        archivedCount: 0,
        conflictCount: 0,
        expiredGrantCount: 0,
        revocationAlertCount: 0,
        hasConfig: false,
        warnings: [],
      };
      vaultsByDid[activeDid] = [...(vaultsByDid[activeDid] ?? []), v];
      return v;
    },

    async listItems(vault?: string, includeArchived = false, includeTrashed = false) {
      requireUnlocked();
      const allowedVaults = new Set((vaultsByDid[activeDid] ?? []).map((v) => v.vault));
      return items
        .filter((it) => {
          if (vault && it.vault !== vault) return false;
          if (!vault && !allowedVaults.has(it.vault)) return false;
          if (it.trashed && !includeTrashed) return false;
          if (it.archived && !includeArchived) return false;
          return true;
        })
        .map(toSummary);
    },

    async searchSpotlight(query: string, limit = 40) {
      requireUnlocked();
      const summaries = items.filter((i) => !i.trashed && !i.archived).map(toSummary);
      return runSpotlightFilter(summaries, query, limit).results;
    },

    async getItem(vault: string, nameOrId: string) {
      requireUnlocked();
      return buildItemDetail(findItem(vault, nameOrId));
    },

    async revealField(vault: string, itemId: string, scope: string, key: string): Promise<RevealedField> {
      requireUnlocked();
      const it = findItem(vault, itemId);
      if (it.kind === '#Passkey' && key === 'privateKey') {
        throw new Error('unauthorized: passkey private keys cannot cross the WebView IPC boundary');
      }
      if (scope === 'field') {
        const val = it.fields[key];
        if (val === undefined) throw new Error(`field ${key} not found`);
        return { vault, itemId: it.itemId, scope, key, value: val };
      }
      if (scope.startsWith('section:')) {
        const [section, field] = scope.slice('section:'.length).split(':').map(Number);
        const f = it.sections[section]?.fields[field];
        if (f?.label !== key) throw new Error(`field ${key} not found`);
        return { vault, itemId: it.itemId, scope, key, value: f.value };
      }
      throw new Error('invalid reveal scope');
    },

    async copyField(vault: string, itemId: string, scope: string, key: string) {
      requireUnlocked();
      findItem(vault, itemId);
      if (scope === 'field' && key === 'privateKey') {
        throw new Error('unauthorized: passkey private keys cannot be copied');
      }
      clipGeneration++;
      clipActive = true;
      return { active: true, remainingSecs: 30, generation: clipGeneration };
    },

    async getTotp(vault: string, nameOrId: string) {
      requireUnlocked();
      findItem(vault, nameOrId);
      const sec = Math.floor(Date.now() / 1000);
      return {
        code: String(100000 + ((Math.floor(sec / 30) * 7919) % 899999)).padStart(6, '0'),
        period: 30,
        remaining: 30 - (sec % 30),
      };
    },

    async putItem(input: PutItemInput) {
      requireUnlocked();
      const base = input.replaces;
      const existing = base ? items.find((i) => i.vault === input.vault && i.itemId === base.itemId) : undefined;
      if (base && existing?.version !== base.version) {
        throw new Error(`"${input.name}" was changed since it was opened. Open it again, then edit it`);
      }
      if (items.some((i) => i !== existing && !i.trashed && i.vault === input.vault && i.name === input.name.trim())) {
        throw new Error(`an item named "${input.name.trim()}" already exists in this vault`);
      }
      const vObj = (vaultsByDid[activeDid] ?? []).find((v) => v.vault === input.vault);
      const nowSec = Math.floor(Date.now() / 1000);
      if (existing) {
        const nextFields: Record<string, string> = {};
        for (const [k, v] of Object.entries(input.fields)) {
          if (v === '__DERN_PRESERVE__') {
            if (existing.fields[k] !== undefined) nextFields[k] = existing.fields[k];
          } else if (v !== '') {
            nextFields[k] = v;
          }
        }
        existing.version += 1;
        existing.name = input.name.trim();
        existing.fields = nextFields;
        const shown = existing.sections;
        existing.sections = input.sections.map((s) => ({
          title: s.title,
          fields: s.fields.map((f) => ({
            label: f.label,
            value: f.preservedFrom
              ? (shown[f.preservedFrom.section]?.fields[f.preservedFrom.field]?.value ?? '')
              : f.value,
            kind: f.kind,
          })),
        }));
        existing.notes = input.notes;
        existing.tags = input.tags;
        existing.favorite = input.favorite;
        existing.archived = input.archived;
        existing.urls = input.urls;
        existing.updatedAt = nowSec;
        existing.history.push({
          version: existing.version,
          epoch: vObj?.epoch ?? 1,
          digestHex: `${existing.version}`.padStart(64, 'a'),
          authorDid: activeDid,
          authorDevice: 'dev-macbook-pro',
          createdAt: nowSec,
          name: existing.name,
          kind: existing.kind,
          fields: { ...existing.fields },
          notes: existing.notes,
          tags: [...existing.tags],
          archived: existing.archived,
          trashed: existing.trashed,
          favorite: existing.favorite,
        });
        return buildItemDetail(existing);
      }

      const created: InternalItem = {
        vault: input.vault,
        vaultName: vObj?.name ?? 'Vault',
        itemId: randomPreviewId('item'),
        name: input.name.trim(),
        kind: input.kind.trim(),
        version: 1,
        fields: Object.fromEntries(Object.entries(input.fields).filter(([, v]) => v !== '' && v !== '__DERN_PRESERVE__')),
        notes: input.notes,
        tags: input.tags,
        favorite: input.favorite,
        archived: input.archived,
        trashed: false,
        needsRotation: false,
        urls: input.urls,
        sections: input.sections.map((s) => ({
          title: s.title,
          fields: s.fields.map((f) => ({ label: f.label, value: f.value, kind: f.kind })),
        })),
        passkeys: [],
        attachments: [],
        createdAt: nowSec,
        updatedAt: nowSec,
        deletedAt: null,
        history: [],
      };
      items.push(created);
      if (vObj) vObj.itemCount += 1;
      return buildItemDetail(created);
    },

    async trashItem(vault: string, nameOrId: string) {
      requireUnlocked();
      const it = findItem(vault, nameOrId);
      it.trashed = true;
      it.deletedAt = Math.floor(Date.now() / 1000);
    },

    async restoreTrashedItem(vault: string, nameOrId: string) {
      requireUnlocked();
      const it = findItem(vault, nameOrId);
      it.trashed = false;
      it.deletedAt = null;
      return buildItemDetail(it);
    },

    async purgeTrashedItem(vault: string, nameOrId: string) {
      requireUnlocked();
      const idx = items.findIndex((i) => i.vault === vault && (i.itemId === nameOrId || i.name === nameOrId));
      if (idx >= 0) items.splice(idx, 1);
    },

    async setFavorite(vault: string, nameOrId: string, favorite: boolean) {
      requireUnlocked();
      const it = findItem(vault, nameOrId);
      it.favorite = favorite;
      return buildItemDetail(it);
    },

    async setArchived(vault: string, nameOrId: string, archived: boolean) {
      requireUnlocked();
      const it = findItem(vault, nameOrId);
      it.archived = archived;
      return buildItemDetail(it);
    },

    async itemHistory(vault: string, nameOrId: string): Promise<ItemVersion[]> {
      requireUnlocked();
      const it = findItem(vault, nameOrId);
      const hist = it.history.length > 0 ? it.history : [
        {
          version: it.version,
          epoch: 1,
          digestHex: 'c0ffee'.padEnd(64, '0'),
          authorDid: activeDid,
          authorDevice: 'dev-macbook-pro',
          createdAt: it.updatedAt,
          name: it.name,
          kind: it.kind,
          fields: it.fields,
          notes: it.notes,
          tags: it.tags,
          archived: it.archived,
          trashed: it.trashed,
          favorite: it.favorite,
        },
      ];
      return hist
        .map((h, i) => {
          const prev = i > 0 ? hist[i - 1] : null;
          const keys = new Set([...Object.keys(prev?.fields ?? {}), ...Object.keys(h.fields)]);
          const diffs: ItemVersion['diffs'] = [];
          for (const k of keys) {
            const sec = isSecretKey(h.kind, k);
            const oldV = prev?.fields[k];
            const newV = h.fields[k];
            if (oldV === undefined && newV !== undefined) {
              diffs.push({ key: k, change: 'added', secret: sec, oldPreview: null, newPreview: sec ? '••••••••' : newV });
            } else if (oldV !== undefined && newV === undefined) {
              diffs.push({ key: k, change: 'removed', secret: sec, oldPreview: sec ? '••••••••' : oldV, newPreview: null });
            } else if (oldV !== newV) {
              diffs.push({ key: k, change: 'modified', secret: sec, oldPreview: sec ? '•••••••• (previous)' : oldV!, newPreview: sec ? '•••••••• (updated)' : newV! });
            }
          }
          return {
            version: h.version,
            epoch: h.epoch,
            digestHex: h.digestHex,
            authorDid: h.authorDid,
            authorDevice: h.authorDevice,
            createdAt: h.createdAt,
            name: h.name,
            kind: h.kind,
            archived: h.archived,
            trashed: h.trashed,
            favorite: h.favorite,
            diffs,
          };
        })
        .reverse();
    },

    async restoreVersion(vault: string, nameOrId: string, version: number) {
      requireUnlocked();
      const it = findItem(vault, nameOrId);
      const target = it.history.find((h) => h.version === version);
      if (target) {
        it.version += 1;
        it.fields = { ...target.fields };
        it.notes = target.notes;
        it.updatedAt = Math.floor(Date.now() / 1000);
        it.history.push({
          ...target,
          version: it.version,
          createdAt: it.updatedAt,
          digestHex: `${it.version}`.padStart(64, 'e'),
        });
      }
      return buildItemDetail(it);
    },

    async listConflicts(vault: string) {
      requireUnlocked();
      return conflictsByVault[vault] ?? [];
    },

    async resolveConflict(vault: string, itemId: string, branchDigestHex: string) {
      requireUnlocked();
      const list = conflictsByVault[vault] ?? [];
      const conflict = list.find((c) => c.itemId === itemId);
      const it = findItem(vault, itemId);
      if (conflict) {
        const chosen = [conflict.winner, ...conflict.branches].find(
          (b) => b.digestHex === branchDigestHex,
        );
        if (chosen) {
          for (const f of chosen.fields) {
            if (!f.secret && f.value !== null) {
              it.fields[f.key] = f.value;
            }
          }
          it.notes = chosen.notes;
        }
        conflictsByVault[vault] = list.filter((c) => c.itemId !== itemId);
      }
      it.version += 1;
      return buildItemDetail(it);
    },

    async uploadAttachment(vault: string, itemNameOrId: string, filename: string, mimeType: string, dataB64: string) {
      requireUnlocked();
      const it = findItem(vault, itemNameOrId);
      const att: AttachmentMeta = {
        blobId: randomPreviewId('blob'),
        filename,
        mimeType,
        sizeBytes: Math.floor((dataB64.length * 3) / 4),
        sha256Prefix: 'e4d909c290d0fb1c',
      };
      it.attachments.push(att);
      return att;
    },

    async downloadAttachment(vault: string, itemNameOrId: string, blobId: string): Promise<SavedAttachment> {
      requireUnlocked();
      const it = findItem(vault, itemNameOrId);
      const att = it.attachments.find((a) => a.blobId === blobId);
      if (!att) throw new Error('attachment not found');
      return { attachment: att, savedPath: `/Users/alice/.dern/downloads/${att.filename}` };
    },

    async deleteAttachment(vault: string, itemNameOrId: string, blobId: string) {
      requireUnlocked();
      const it = findItem(vault, itemNameOrId);
      it.attachments = it.attachments.filter((a) => a.blobId !== blobId);
      return buildItemDetail(it);
    },

    async generatePassword(length: number, symbols: boolean) {
      const len = Math.max(8, Math.min(128, length));
      const base = 'abcdefghijkmnopqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789';
      const chars = symbols ? `${base}!#$%&*+-=?@^_` : base;
      const buf = new Uint32Array(len);
      crypto.getRandomValues(buf);
      return Array.from(buf, (n) => chars[n % chars.length]).join('');
    },

    async copyGeneratedPassword() {
      clipGeneration++;
      clipActive = true;
      return { active: true, remainingSecs: 30, generation: clipGeneration };
    },

    async clipboardStatus(): Promise<ClipboardStatus> {
      return { active: clipActive, remainingSecs: clipActive ? 30 : 0, generation: clipGeneration };
    },

    async wipeClipboard() {
      clipActive = false;
      return { active: false, remainingSecs: 0, generation: clipGeneration };
    },

    async listCoreTypes() {
      return CORE_TYPES;
    },

    async getCueConfig(vault: string): Promise<VaultConfig> {
      requireUnlocked();
      if (!configsByVault[vault]) {
        const f = defaultFiles();
        configsByVault[vault] = { version: 2, files: { ...f }, remote: { ...f } };
      }
      const cfg = configsByVault[vault];
      const vObj = (vaultsByDid[activeDid] ?? []).find((v) => v.vault === vault);
      const diffs: ConfigFileDiff[] = Object.keys(cfg.files).map((p) => ({
        path: p,
        status: cfg.files[p] === cfg.remote[p] ? 'unchanged' : 'modified',
        localContent: cfg.files[p] ?? null,
        remoteContent: cfg.remote[p] ?? null,
      }));
      return {
        vault,
        vaultName: vObj?.name ?? 'Vault',
        remoteVersion: cfg.version,
        pulledVersion: cfg.version,
        files: { ...cfg.files },
        diffs,
      };
    },

    async pullCueConfig(vault: string) {
      requireUnlocked();
      const cur = await this.getCueConfig(vault);
      configsByVault[vault].files = { ...configsByVault[vault].remote };
      return {
        ...cur,
        files: { ...configsByVault[vault].remote },
        diffs: cur.diffs.map((d) => ({ ...d, status: 'unchanged' as const })),
      };
    },

    async previewCueConfig(vault: string, files: Record<string, string>, sampleItem?: SampleCueItemInput): Promise<CueEvalPreview> {
      requireUnlocked();
      if (!files['cue.mod/module.cue']) {
        return {
          valid: false,
          errors: ['missing cue.mod/module.cue'],
          warnings: [],
          evaluatedItems: {},
          envVars: {},
        };
      }
      const hasBraceMismatch = Object.entries(files).some(([p, src]) => {
        if (!p.endsWith('.cue')) return false;
        const opens = (src.match(/\{/g) ?? []).length;
        const closes = (src.match(/\}/g) ?? []).length;
        return opens !== closes;
      });
      if (hasBraceMismatch) {
        return {
          valid: false,
          errors: ['CUE syntax error: unmatched braces in module'],
          warnings: [],
          evaluatedItems: {},
          envVars: {},
        };
      }
      const evaluatedItems: Record<string, Record<string, unknown>> = {};
      for (const it of items.filter((i) => i.vault === vault && !i.trashed)) {
        if (it.kind === '#Database') {
          const scheme = it.fields.scheme || 'postgres';
          const user = it.fields.user || 'user';
          const host = it.fields.host || 'localhost';
          const port = it.fields.port || '5432';
          const dbName = it.fields.name || 'db';
          evaluatedItems[it.name] = {
            user,
            password: '••••••••••••',
            host,
            port,
            name: dbName,
            scheme,
            url: `${scheme}://${user}:••••••••@${host}:${port}/${dbName}`,
          };
        } else {
          evaluatedItems[it.name] = Object.fromEntries(
            Object.entries(it.fields).map(([k, v]) => [k, isSecretKey(it.kind, k) ? '••••••••••••' : v]),
          );
        }
      }
      if (sampleItem && sampleItem.kind === '#Database') {
        const scheme = sampleItem.fields.scheme || 'postgres';
        const user = sampleItem.fields.user || 'app';
        const host = sampleItem.fields.host || 'db.local';
        const port = sampleItem.fields.port || '5432';
        const dbName = sampleItem.fields.name || 'appdb';
        evaluatedItems[sampleItem.name] = {
          user,
          password: '••••••••••••',
          host,
          port,
          name: dbName,
          scheme,
          url: `${scheme}://${user}:••••••••@${host}:${port}/${dbName}`,
        };
      }
      const envVars: Record<string, string> = {};
      if ((files['vault.cue'] ?? '').includes('ANALYTICS_DB_URL')) {
        envVars.ANALYTICS_DB_URL = 'postgres://analytics_rw:••••••••@db.internal.rawkode.academy:5432/analytics_prod';
      }
      return {
        valid: true,
        errors: [],
        warnings: [],
        evaluatedItems,
        envVars,
      };
    },

    async pushCueConfig(vault: string, files: Record<string, string>) {
      requireUnlocked();
      const prev = configsByVault[vault] ?? { version: 1, files, remote: files };
      configsByVault[vault] = {
        version: prev.version + 1,
        files: { ...files },
        remote: { ...files },
      };
      return this.getCueConfig(vault);
    },

    async getDeviceTree(): Promise<DeviceTree> {
      requireUnlocked();
      return {
        did: activeDid,
        rootFingerprint: '8f3c91a4d2b077e12a4b5c6d7e8f9a0b1c2d3e4f5a6b7c8d9e0f1a2b3c4d5e6f',
        nodes: deviceNodes.map((n) => ({ ...n })),
        revokedIds: deviceNodes.filter((n) => n.revoked).map((n) => n.deviceId),
      };
    },

    async revokeDevice(deviceId: string) {
      requireUnlocked();
      const target = deviceNodes.find((n) => n.deviceId === deviceId);
      if (!target) throw new Error(`device ${deviceId} not found`);
      if (target.wouldRevokeSelf) {
        throw new Error('cannot revoke current device or its vouch ancestor');
      }
      target.revoked = true;
      for (const cid of target.cascadeRevokeIds) {
        const child = deviceNodes.find((n) => n.deviceId === cid);
        if (child) child.revoked = true;
      }
      return (vaultsByDid[activeDid] ?? []).map((v) => v.vault);
    },

    async startPairingSponsor(ticket?: string, _rootAuth?: RootAuthInput, _reauth?: ReauthInput) {
      requireUnlocked();
      const sessionId = randomPreviewId('pair-sp');
      const session: PairingSession = {
        sessionId,
        mode: 'sponsor',
        state: 'AwaitingApproval',
        ticket: ticket ? null : `dernpair:preview-${sessionId}`,
        qrSvg: ticket ? null : SAMPLE_QR_SVG,
        sasCode: '4829 1037',
        peerDeviceName: 'New MacBook Air',
        peerDeviceKind: 'full',
        peerDeviceId: 'dev-new-air-91',
        error: null,
      };
      pairingSessions[sessionId] = session;
      return session;
    },

    async pairingStatus(sessionId: string) {
      const s = pairingSessions[sessionId];
      if (!s) throw new Error('pairing session not found');
      return s;
    },

    async respondPairing(sessionId: string, approved: boolean) {
      const s = pairingSessions[sessionId];
      if (!s) throw new Error('pairing session not found');
      s.state = approved ? 'Done' : 'Failed';
      if (approved && s.mode === 'sponsor' && s.peerDeviceId) {
        if (!deviceNodes.some((d) => d.deviceId === s.peerDeviceId)) {
          deviceNodes.push({
            deviceId: s.peerDeviceId,
            name: s.peerDeviceName ?? 'Paired Device',
            kind: s.peerDeviceKind ?? 'full',
            issuer: 'dev-macbook-pro',
            isCurrentDevice: false,
            revoked: false,
            children: [],
            cascadeRevokeIds: [],
            wouldRevokeSelf: false,
          });
        }
      }
      if (approved && onboardingPairingIds.has(sessionId)) {
        onboardingPairingIds.delete(sessionId);
        keyringExists = true;
        unlocked = true;
        lastLockReason = null;
      }
      return { ...s };
    },

    async listMembers(vault: string) {
      requireUnlocked();
      return membersByVault[vault] ?? [
        {
          did: activeDid,
          role: 'owner',
          expiresAt: null,
          expired: false,
          confirmed: true,
          fingerprint: '8f3c91a4d2b077e12a4b5c6d7e8f9a0b1c2d3e4f5a6b7c8d9e0f1a2b3c4d5e6f',
          isSelf: true,
        },
      ];
    },

    async checkAccount(handleOrDid: string): Promise<AccountCheck> {
      requireUnlocked();
      const did = handleOrDid.startsWith('did:')
        ? handleOrDid
        : `did:plc:${handleOrDid.replace(/[^a-z0-9]/gi, '').slice(0, 12) || 'member'}`;
      return {
        did,
        fingerprint: '77aa88bb99cc00dd11ee22ff33aa44bb55cc66dd77ee88ff9900aabbccddeeff',
        confirmed: false,
      };
    },

    async confirmAccount(did: string, fingerprint: string, _reauth: ReauthInput) {
      requireUnlocked();
      return { did, fingerprint, confirmed: true };
    },

    async shareVault(vault: string, did: string, role: string, ttlSecs?: number, _reauth?: ReauthInput) {
      requireUnlocked();
      const list = membersByVault[vault] ?? [];
      const expiresAt = ttlSecs ? Math.floor(Date.now() / 1000) + ttlSecs : null;
      const existing = list.find((m) => m.did === did);
      if (existing) {
        existing.role = role;
        existing.expiresAt = expiresAt;
      } else {
        list.push({
          did,
          role,
          expiresAt,
          expired: false,
          confirmed: true,
          fingerprint: '77aa88bb99cc00dd11ee22ff33aa44bb55cc66dd77ee88ff9900aabbccddeeff',
          isSelf: false,
        });
      }
      membersByVault[vault] = list;
      return `dern://join/${vault}#8f3c91a4d2b077e12a4b5c6d7e8f9a0b1c2d3e4f5a6b7c8d9e0f1a2b3c4d5e6f`;
    },

    async unshareVault(vault: string, did: string) {
      requireUnlocked();
      membersByVault[vault] = (membersByVault[vault] ?? []).filter((m) => m.did !== did);
      const vObj = (vaultsByDid[activeDid] ?? []).find((v) => v.vault === vault);
      if (vObj) vObj.epoch += 1;
      return vObj?.epoch ?? 2;
    },

    async sweepVault(vault: string) {
      requireUnlocked();
      const list = membersByVault[vault] ?? [];
      const expired = list.filter((m) => m.expired).map((m) => m.did);
      membersByVault[vault] = list.filter((m) => !m.expired);
      return expired;
    },

    async rotateVault(vault: string) {
      requireUnlocked();
      const vObj = (vaultsByDid[activeDid] ?? []).find((v) => v.vault === vault);
      if (vObj) vObj.epoch += 1;
      return vObj?.epoch ?? 2;
    },

    async listApprovals() {
      return approvals.map((a) => ({ ...a }));
    },

    async resolveApproval(id: string, approved: boolean, confirmCode?: string) {
      const req = approvals.find((a) => a.id === id);
      if (!req) throw new Error('approval request not found');
      if (approved && req.kind === 'nmhPairing' && confirmCode?.trim() !== req.sasCode) {
        throw new Error('6-digit SAS pairing confirmation code mismatch');
      }
      req.status = approved ? 'approved' : 'denied';
      return { ...req };
    },

    async validateUrl(raw: string) {
      const u = new URL(raw);
      if (u.protocol !== 'https:' && !(u.protocol === 'http:' && (u.hostname === 'localhost' || u.hostname === '127.0.0.1'))) {
        throw new Error('unsafe URL scheme');
      }
      return u.toString();
    },

    async runWatchtower(checkBreaches: boolean, includeArchived = false): Promise<WatchtowerReport> {
      requireUnlocked();
      const allowedVaults = new Set((vaultsByDid[activeDid] ?? []).map((v) => v.vault));
      const allFindings: WatchtowerFinding[] = [];
      // Mirrors the real IDs, which end in the item's record revision so a
      // dismissal never hides an alert raised by a later write.
      const itemDismissalId = (category: string, it: InternalItem) =>
        `${category}:${it.vault}:${it.itemId}:r${String(it.version).padStart(16, '0')}`;
      let totalItemsAudited = 0;
      let totalPasswordsAudited = 0;

      const pwMap = new Map<string, InternalItem[]>();
      const knownBreached = new Set(['password', '123456', 'db-super-secret-password']);

      for (const it of items) {
        if (!allowedVaults.has(it.vault) || it.trashed || (!includeArchived && it.archived)) {
          continue;
        }
        totalItemsAudited += 1;
        const pw = it.fields.password;
        if (pw) {
          totalPasswordsAudited += 1;
          const list = pwMap.get(pw) ?? [];
          list.push(it);
          pwMap.set(pw, list);

          const strength = measurePreviewStrength(pw);
          if (strength.level === 'weak' || strength.level === 'fair') {
            allFindings.push({
              dismissalId: itemDismissalId('weak_password', it),
              category: 'weakPassword',
              severity: strength.level === 'weak' ? 'high' : 'medium',
              title: `Weak password on ${it.name}`,
              detail: `Estimated effective entropy is ${Math.round(strength.effectiveBits)} bits (${strength.level}).`,
              recommendation: 'Replace with a 20+ character generated password or 6-word Diceware passphrase.',
              vault: it.vault,
              vaultName: it.vaultName,
              itemId: it.itemId,
              itemName: it.name,
              itemKind: it.kind,
              maskedHint: `${it.fields.username || it.fields.user || it.name} · ••••••••••••`,
              subjectDid: null,
              serviceDomain: null,
              documentationUrl: null,
              breachCount: null,
              expiresAt: null,
              reuseGroup: null,
              relatedItems: [],
            });
          }

          if (checkBreaches && knownBreached.has(pw)) {
            allFindings.push({
              dismissalId: itemDismissalId('breached', it),
              category: 'breachedPassword',
              severity: 'critical',
              title: `Breached password on ${it.name}`,
              detail: 'This password appeared 42 time(s) in known data breaches (verified via k-Anonymity).',
              recommendation: 'Generate and save a new unique password immediately.',
              vault: it.vault,
              vaultName: it.vaultName,
              itemId: it.itemId,
              itemName: it.name,
              itemKind: it.kind,
              maskedHint: `${it.fields.username || it.fields.user || it.name} · ••••••••••••`,
              subjectDid: null,
              serviceDomain: null,
              documentationUrl: null,
              breachCount: 42,
              expiresAt: null,
              reuseGroup: null,
              relatedItems: [],
            });
          }
        }

        if (it.needsRotation) {
          allFindings.push({
            dismissalId: itemDismissalId('needs_rotation', it),
            category: 'needsRotation',
            severity: 'high',
            title: `Secret rotation required for ${it.name}`,
            detail: 'This item is flagged needs_rotation after a member removal or device revocation.',
            recommendation: 'Rotate this credential at its upstream service and clear the rotation flag.',
            vault: it.vault,
            vaultName: it.vaultName,
            itemId: it.itemId,
            itemName: it.name,
            itemKind: it.kind,
            maskedHint: `${it.fields.username || it.fields.user || it.name} · ••••••••••••`,
            subjectDid: null,
            serviceDomain: null,
            documentationUrl: null,
            breachCount: null,
            expiresAt: null,
            reuseGroup: null,
            relatedItems: [],
          });
        }

        for (const u of [...it.urls.map((b) => b.url), it.fields.url ?? ''].filter(Boolean)) {
          if (u.startsWith('http://') && !u.startsWith('http://localhost') && !u.startsWith('http://127.0.0.1')) {
            allFindings.push({
              dismissalId: `insecure_url:${it.vault}:${it.itemId}:${u}`,
              category: 'insecureUrl',
              severity: 'high',
              title: `Insecure HTTP URL on ${it.name}`,
              detail: `URL "${u}" allows plaintext HTTP matching.`,
              recommendation: 'Upgrade the saved URL to https:// so credentials never autofill over HTTP.',
              vault: it.vault,
              vaultName: it.vaultName,
              itemId: it.itemId,
              itemName: it.name,
              itemKind: it.kind,
              maskedHint: `${it.fields.username || it.name} · ••••••••••••`,
              subjectDid: null,
              serviceDomain: null,
              documentationUrl: null,
              breachCount: null,
              expiresAt: null,
              reuseGroup: null,
              relatedItems: [],
            });
          }
        }
      }

      let reuseGroup = 1;
      for (const groupItems of pwMap.values()) {
        if (groupItems.length >= 2) {
          const gid = reuseGroup++;
          for (const it of groupItems) {
            allFindings.push({
              dismissalId: itemDismissalId('reused', it),
              category: 'reusedPassword',
              severity: 'high',
              title: `Reused password on ${it.name}`,
              detail: `Shared across ${groupItems.length} items.`,
              recommendation: 'Generate a unique password for each account.',
              vault: it.vault,
              vaultName: it.vaultName,
              itemId: it.itemId,
              itemName: it.name,
              itemKind: it.kind,
              maskedHint: `${it.fields.username || it.fields.user || it.name} · ••••••••••••`,
              subjectDid: null,
              serviceDomain: null,
              documentationUrl: null,
              breachCount: null,
              expiresAt: null,
              reuseGroup: gid,
              relatedItems: groupItems
                .filter((p) => !(p.vault === it.vault && p.itemId === it.itemId))
                .map((p) => ({
                  vault: p.vault,
                  vaultName: p.vaultName,
                  itemId: p.itemId,
                  itemName: p.name,
                })),
            });
          }
        }
      }

      for (const v of vaultsByDid[activeDid] ?? []) {
        for (const m of membersByVault[v.vault] ?? []) {
          if (m.expired) {
            allFindings.push({
              dismissalId: `expired_grant:${v.vault}:${m.did}`,
              category: 'expiredVaultGrant',
              severity: 'high',
              title: `Expired vault grant in ${v.name}`,
              detail: `Member ${m.did} access expired and is pending sweep.`,
              recommendation: 'Sweep expired members and rotate the vault key.',
              vault: v.vault,
              vaultName: v.name,
              itemId: null,
              itemName: null,
              itemKind: null,
              maskedHint: null,
              subjectDid: m.did,
              serviceDomain: null,
              documentationUrl: null,
              breachCount: null,
              expiresAt: m.expiresAt,
              reuseGroup: null,
              relatedItems: [],
            });
          }
        }
      }

      const activeFindings = allFindings.filter((f) => !watchtowerDismissals.has(f.dismissalId));
      const dismissedFindings = allFindings.filter((f) => watchtowerDismissals.has(f.dismissalId));

      let penalty = 0;
      for (const f of activeFindings) {
        if (f.severity === 'critical') penalty += 25;
        else if (f.severity === 'high') penalty += 15;
        else if (f.severity === 'medium') penalty += 8;
        else if (f.severity === 'low') penalty += 3;
      }

      return {
        auditedAt: Math.floor(Date.now() / 1000),
        summary: {
          overallScore: Math.max(0, 100 - penalty),
          totalItemsAudited,
          totalPasswordsAudited,
          breachedPasswords: activeFindings.filter((f) => f.category === 'breachedPassword').length,
          hibpUnavailable: !checkBreaches,
          weakPasswords: activeFindings.filter((f) => f.category === 'weakPassword').length,
          reusedPasswords: activeFindings.filter((f) => f.category === 'reusedPassword').length,
          insecureUrls: activeFindings.filter((f) => f.category === 'insecureUrl').length,
          missingTwoFactor: activeFindings.filter((f) => f.category === 'missingTwoFactor').length,
          passkeyUpgrades: activeFindings.filter((f) => f.category === 'passkeyAvailable').length,
          needsRotation: activeFindings.filter((f) => f.category === 'needsRotation').length,
          expiredOrExpiringDocuments: activeFindings.filter(
            (f) => f.category === 'expiredDocument' || f.category === 'expiringDocument',
          ).length,
          expiredVaultGrants: activeFindings.filter((f) => f.category === 'expiredVaultGrant').length,
          revocationAlerts: activeFindings.filter((f) => f.category === 'revokedDeviceAlert').length,
          unconfirmedMembers: activeFindings.filter((f) => f.category === 'unconfirmedMember').length,
          expiringOauthSessions: activeFindings.filter((f) => f.category === 'oauthExpiring').length,
          dismissedCount: dismissedFindings.length,
        },
        findings: activeFindings,
        dismissedFindings,
        warnings: checkBreaches ? [] : ['Online HIBP k-Anonymity check disabled; local Watchtower checks only.'],
      };
    },

    async dismissWatchtowerAlert(dismissalId: string, dismiss: boolean) {
      requireUnlocked();
      if (dismiss) {
        watchtowerDismissals.add(dismissalId);
      } else {
        watchtowerDismissals.delete(dismissalId);
      }
    },

    async generateSecret(
      request: GeneratorInput,
      domain?: string,
      recordInHistory = true,
    ): Promise<GeneratedSecret> {
      let value = '';
      let publicValue: string | null = null;
      let fingerprint: string | null = null;

      if (request.kind === 'password') {
        const len = Math.max(8, Math.min(128, request.length));
        const amb = new Set(['0', 'O', '1', 'l', 'I']);
        const filt = (s: string) =>
          request.excludeAmbiguous ? Array.from(s).filter((c) => !amb.has(c)).join('') : s;
        const classes: string[] = [];
        if (request.uppercase) classes.push(filt('ABCDEFGHIJKLMNOPQRSTUVWXYZ'));
        if (request.lowercase) classes.push(filt('abcdefghijklmnopqrstuvwxyz'));
        if (request.digits) classes.push(filt('0123456789'));
        if (request.symbols) classes.push(filt('!#$%&()*+,-./:;<=>?@[]^_{|}~'));
        if (request.customCharset) classes.push(filt(request.customCharset));
        const valid = classes.filter((c) => c.length > 0);
        if (valid.length === 0) throw new Error('at least one character class must be enabled');
        const pool = valid.join('');
        const out: string[] = valid.map((c) => c[randomIndex(c.length)]!);
        while (out.length < len) out.push(pool[randomIndex(pool.length)]!);
        for (let i = out.length - 1; i > 0; i--) {
          const j = randomIndex(i + 1);
          [out[i], out[j]] = [out[j]!, out[i]!];
        }
        value = out.join('');
      } else if (request.kind === 'passphrase') {
        const count = Math.max(3, Math.min(12, request.words));
        const chosen: string[] = [];
        for (let i = 0; i < count; i++) {
          const w = PREVIEW_EFF_WORDS[randomIndex(PREVIEW_EFF_WORDS.length)]!;
          if (request.caseStyle === 'title') {
            chosen.push(w[0]!.toUpperCase() + w.slice(1));
          } else if (request.caseStyle === 'upper') {
            chosen.push(w.toUpperCase());
          } else if (request.caseStyle === 'randomWord') {
            chosen.push(randomIndex(2) === 1 ? w[0]!.toUpperCase() + w.slice(1) : w);
          } else {
            chosen.push(w);
          }
        }
        if (request.includeNumber) {
          const idx = randomIndex(chosen.length);
          chosen[idx] = `${chosen[idx]}${randomIndex(10)}`;
        }
        if (request.includeSymbol) {
          const syms = '!@#$%&*+=?';
          const idx = randomIndex(chosen.length);
          chosen[idx] = `${chosen[idx]}${syms[randomIndex(syms.length)]}`;
        }
        value = chosen.join(request.separator);
      } else if (request.kind === 'pin') {
        const len = Math.max(4, Math.min(16, request.length));
        while (true) {
          const digits = Array.from({ length: len }, () => String(randomIndex(10)));
          const pin = digits.join('');
          const allSame = digits.every((d) => d === digits[0]);
          const seqAsc = digits.every((d, idx) => idx === 0 || (Number(digits[idx - 1]) + 1) % 10 === Number(d));
          const seqDesc = digits.every((d, idx) => idx === 0 || (Number(d) + 1) % 10 === Number(digits[idx - 1]));
          if (!request.avoidTrivial || (!allSame && !seqAsc && !seqDesc)) {
            value = pin;
            break;
          }
        }
      } else if (request.kind === 'apiToken') {
        const prefix = request.prefix?.trim() || '';
        if (request.format === 'uuidV4') {
          const bytes = new Uint8Array(16);
          globalThis.crypto.getRandomValues(bytes);
          bytes[6] = ((bytes[6] ?? 0) & 0x0f) | 0x40;
          bytes[8] = ((bytes[8] ?? 0) & 0x3f) | 0x80;
          const hex = Array.from(bytes, (b) => b.toString(16).padStart(2, '0')).join('');
          value = `${prefix}${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`;
        } else {
          const byteLen = Math.max(16, Math.min(64, request.byteLen));
          const bytes = new Uint8Array(byteLen);
          globalThis.crypto.getRandomValues(bytes);
          if (request.format === 'hex') {
            value = `${prefix}${Array.from(bytes, (b) => b.toString(16).padStart(2, '0')).join('')}`;
          } else {
            let bin = '';
            for (const b of bytes) bin += String.fromCharCode(b);
            const b64 = btoa(bin).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/g, '');
            value = `${prefix}${b64}`;
          }
        }
      } else {
        const alg = (request.algorithm ?? 'ssh-ed25519').trim().toLowerCase();
        if (alg === 'ssh-rsa' || alg === 'rsa') {
          throw new Error(
            "RSA SSH keys are deferred under Dern's no-rsa policy; use ssh-mldsa44-ed25519 or ssh-ed25519",
          );
        }
        if (alg === 'ssh-mldsa44-ed25519' || alg === 'mldsa44-ed25519' || alg === 'pqc') {
          throw new Error(
            'post-quantum `ssh-mldsa44-ed25519` generation is not yet available in the generator; generate `ssh-ed25519` or store an existing `ssh-mldsa44-ed25519` `#SshKey` item for the SSH agent',
          );
        }
        if (alg && alg !== 'ssh-ed25519' && alg !== 'ed25519') {
          throw new Error(`unsupported SSH key algorithm ${request.algorithm}`);
        }
        const comment = request.comment.trim();
        const seed = new Uint8Array(32);
        globalThis.crypto.getRandomValues(seed);
        let bin = '';
        for (const b of seed) bin += String.fromCharCode(b);
        const pubB64 = btoa(bin);
        publicValue = comment ? `ssh-ed25519 ${pubB64} ${comment}` : `ssh-ed25519 ${pubB64}`;
        fingerprint = `SHA256:${pubB64.slice(0, 43)}`;
        value = `-----BEGIN OPENSSH PRIVATE KEY-----\n${pubB64}\n-----END OPENSSH PRIVATE KEY-----\n`;
      }

      const strength = measurePreviewStrength(value);
      let historyId: string | null = null;
      if (recordInHistory) {
        requireUnlocked();
        historyId = randomPreviewId('gen');
        generatorHistory.unshift({
          id: historyId,
          kind: request.kind,
          value,
          domain: domain?.trim() || null,
          createdAt: Math.floor(Date.now() / 1000),
        });
      }
      return { historyId, kind: request.kind, value, publicValue, fingerprint, strength };
    },

    async measureSecretStrength(secret: string) {
      return measurePreviewStrength(secret);
    },

    async listGeneratorHistory(limit?: number): Promise<GeneratorHistorySummary[]> {
      requireUnlocked();
      const slice = limit ? generatorHistory.slice(0, limit) : generatorHistory;
      return slice.map((e) => ({
        id: e.id,
        kind: e.kind,
        maskedPreview: '••••••••••••',
        valueLen: e.value.length,
        domain: e.domain,
        createdAt: e.createdAt,
      }));
    },

    async revealGeneratorHistoryEntry(id: string): Promise<RevealedGeneratorEntry> {
      requireUnlocked();
      const found = generatorHistory.find((e) => e.id === id);
      if (!found) throw new Error(`not found: generator history entry ${id}`);
      return { ...found };
    },

    async copyGeneratorHistoryEntry(id: string): Promise<ClipboardStatus> {
      requireUnlocked();
      const found = generatorHistory.find((e) => e.id === id);
      if (!found) throw new Error(`not found: generator history entry ${id}`);
      clipActive = true;
      clipGeneration += 1;
      return { active: true, remainingSecs: 30, generation: clipGeneration };
    },

    async copyGeneratedSecret(secret: string): Promise<ClipboardStatus> {
      if (!secret) throw new Error('secret is empty');
      clipActive = true;
      clipGeneration += 1;
      return { active: true, remainingSecs: 30, generation: clipGeneration };
    },

    async clearGeneratorHistory() {
      requireUnlocked();
      generatorHistory.length = 0;
    },

    async previewImport(input: ImportPreviewInput): Promise<ImportPreview> {
      requireUnlocked();
      const rawText = input.dataB64 ? decodeBase64ToText(input.dataB64) : '';
      const parsedItems: StagedPreviewBatch['parsedItems'] = [];
      const warnings: StagedPreviewBatch['warnings'] = [];
      const defaultVault = input.vaultName?.trim() || 'Personal';

      if (input.format === 'dotEnv') {
        const envFields: Record<string, string> = {};
        for (const line of rawText.split(/\r?\n/)) {
          const t = line.trim();
          if (!t || t.startsWith('#')) continue;
          const eq = t.indexOf('=');
          if (eq > 0) {
            const k = t.slice(0, eq).trim();
            const v = t.slice(eq + 1).trim().replace(/^["']|["']$/g, '');
            if (input.smartSplit && k.includes('DATABASE_URL')) {
              parsedItems.push({
                vaultName: defaultVault,
                name: k.toLowerCase(),
                kind: '#Database',
                fields: { host: 'db.imported.local', user: 'app', password: v, scheme: 'postgres', port: '5432', name: 'app' },
                urls: [],
                tags: ['imported'],
                notes: null,
                hasTotp: false,
                passkeyCount: 0,
                attachmentCount: 0,
              });
            } else {
              envFields[k] = v;
            }
          }
        }
        if (Object.keys(envFields).length > 0) {
          parsedItems.push({
            vaultName: defaultVault,
            name: input.itemName?.trim() || 'env',
            kind: '#Env',
            fields: envFields,
            urls: [],
            tags: ['imported'],
            notes: null,
            hasTotp: false,
            passkeyCount: 0,
            attachmentCount: 0,
          });
        }
      } else if (input.format === 'jsonSecrets') {
        const obj = JSON.parse(rawText) as Record<string, unknown>;
        const envFields: Record<string, string> = {};
        for (const [k, v] of Object.entries(obj)) {
          if (v !== null && v !== undefined) envFields[k] = String(v);
        }
        parsedItems.push({
          vaultName: defaultVault,
          name: input.itemName?.trim() || 'secrets',
          kind: '#Env',
          fields: envFields,
          urls: [],
          tags: ['imported'],
          notes: null,
          hasTotp: false,
          passkeyCount: 0,
          attachmentCount: 0,
        });
      } else if (input.format === 'bitwardenJson') {
        const doc = JSON.parse(rawText) as {
          items?: Array<{ name?: string; login?: { username?: string; password?: string; totp?: string; uris?: Array<{ uri?: string }> }; notes?: string }>;
        };
        for (const it of doc.items ?? []) {
          const url = it.login?.uris?.[0]?.uri ?? '';
          parsedItems.push({
            vaultName: 'Personal',
            name: it.name || 'Imported Login',
            kind: '#Login',
            fields: {
              username: it.login?.username ?? '',
              password: it.login?.password ?? '',
              ...(url ? { url } : {}),
              ...(it.login?.totp ? { totp: it.login.totp } : {}),
            },
            urls: url ? [{ url, mode: 'domain' }] : [],
            tags: ['bitwarden'],
            notes: it.notes ?? null,
            hasTotp: Boolean(it.login?.totp),
            passkeyCount: 0,
            attachmentCount: 0,
          });
        }
      } else if (input.format === 'dernBackup') {
        if (!input.password) throw new Error('backup password is required for .dern-backup');
        const payload = JSON.parse(rawText) as {
          vaults?: Array<{ name: string; items: Array<{ name: string; kind: string; fields: Record<string, string>; notes?: string | null; tags?: string[] }> }>;
        };
        for (const v of payload.vaults ?? []) {
          for (const it of v.items ?? []) {
            parsedItems.push({
              vaultName: v.name,
              name: it.name,
              kind: it.kind,
              fields: it.fields ?? {},
              urls: it.fields?.url ? [{ url: it.fields.url, mode: 'domain' }] : [],
              tags: it.tags ?? [],
              notes: it.notes ?? null,
              hasTotp: Boolean(it.fields?.totp),
              passkeyCount: it.kind === '#Passkey' ? 1 : 0,
              attachmentCount: 0,
            });
          }
        }
      } else {
        // Generic CSV / archive preview fallback for browser preview
        const lines = rawText.split(/\r?\n/).filter((l) => l.trim().length > 0);
        const startIdx = lines[0]?.toLowerCase().includes('username') || lines[0]?.toLowerCase().includes('url') ? 1 : 0;
        for (let i = startIdx; i < lines.length; i++) {
          const cols = lines[i]!.split(',').map((c) => c.trim().replace(/^"|"$/g, ''));
          if (cols.length >= 2) {
            const name = cols[0] || `Imported Item ${i}`;
            const url = cols.find((c) => c.startsWith('http')) ?? '';
            parsedItems.push({
              vaultName: defaultVault,
              name,
              kind: '#Login',
              fields: {
                username: cols[2] || cols[1] || '',
                password: cols[3] || cols[2] || 'imported-secret',
                ...(url ? { url } : {}),
              },
              urls: url ? [{ url, mode: 'domain' }] : [],
              tags: ['imported'],
              notes: null,
              hasTotp: false,
              passkeyCount: 0,
              attachmentCount: 0,
            });
          }
        }
        if (parsedItems.length === 0) {
          parsedItems.push({
            vaultName: defaultVault,
            name: `Imported ${input.format} Item`,
            kind: '#Login',
            fields: { username: 'imported@example.com', password: 'preview-imported-password' },
            urls: [{ url: 'https://example.com', mode: 'domain' }],
            tags: ['imported'],
            notes: null,
            hasTotp: false,
            passkeyCount: 0,
            attachmentCount: 0,
          });
        }
      }

      const own = vaultsByDid[activeDid] ?? [];
      const sourceVaults = [...new Set(parsedItems.map((i) => i.vaultName))].map((name) => ({
        name,
        itemCount: parsedItems.filter((i) => i.vaultName === name).length,
        previousVault: null,
      }));
      const renamed = new Map<string, string>();
      for (const d of input.destinations ?? []) {
        const existing = own.find((v) => v.vault === d.existingVault)?.name;
        const taken = (name: string) => own.some((v) => v.name.toLowerCase() === name.toLowerCase());
        let fresh = d.sourceVault;
        for (let n = 1; taken(fresh); n += 1) {
          fresh = `${d.sourceVault} (imported${n > 1 ? ` ${n}` : ''})`;
        }
        renamed.set(d.sourceVault, existing ?? fresh);
      }
      for (const it of parsedItems) it.vaultName = renamed.get(it.vaultName) ?? it.vaultName;

      const previewId = randomPreviewId('imp');
      stagedImports.set(previewId, {
        source: input.format,
        parsedItems,
        warnings,
        securityReminder:
          input.format === 'kdbx' || input.format === 'dernBackup'
            ? 'Reminder: verify your imported vaults in Dern before archiving the encrypted source file.'
            : 'Security reminder: your source export file is unencrypted plaintext on disk. Securely delete it after verifying items in Dern.',
      });

      const vaultMap = new Map<string, StagedPreviewBatch['parsedItems']>();
      const typeBreakdown: Record<string, number> = {};
      const conflicts: ImportConflict[] = [];
      for (const it of parsedItems) {
        const arr = vaultMap.get(it.vaultName) ?? [];
        const idx = arr.length;
        arr.push(it);
        vaultMap.set(it.vaultName, arr);
        typeBreakdown[it.kind] = (typeBreakdown[it.kind] ?? 0) + 1;

        const existing = items.find(
          (e) =>
            !e.trashed &&
            e.vaultName.toLowerCase() === it.vaultName.toLowerCase() &&
            e.name.toLowerCase() === it.name.toLowerCase(),
        );
        if (existing) {
          conflicts.push({
            vaultName: it.vaultName,
            itemIndex: idx,
            importedName: it.name,
            importedKind: it.kind,
            existingItemId: existing.itemId,
            existingName: existing.name,
            reason: 'sameName',
            suggestedPolicy: 'rename',
          });
        }
      }

      return {
        previewId,
        source: input.format,
        asksDestination: !['dotEnv', 'jsonSecrets', 'fidoCxf', 'dernBackup'].includes(input.format),
        sourceVaults,
        targetVaults: own.filter((v) => v.role === 'owner').map((v) => ({ vault: v.vault, name: v.name })),
        plannedVaults: Array.from(vaultMap.entries()).map(([name, vItems]) => {
          const tc: Record<string, number> = {};
          for (const x of vItems) tc[x.kind] = (tc[x.kind] ?? 0) + 1;
          return {
            name,
            itemCount: vItems.length,
            attachmentCount: vItems.reduce((s, x) => s + x.attachmentCount, 0),
            passkeyCount: vItems.reduce((s, x) => s + x.passkeyCount, 0),
            typeCounts: tc,
            requiredCoreTypes: Object.keys(tc).map((k) => k.replace(/^#/, '')),
          };
        }),
        totalItems: parsedItems.length,
        totalAttachments: parsedItems.reduce((s, x) => s + x.attachmentCount, 0),
        totalAttachmentBytes: 0,
        totalPasskeys: parsedItems.reduce((s, x) => s + x.passkeyCount, 0),
        typeBreakdown,
        conflicts,
        warnings,
        items: parsedItems.map((it, idx) => ({
          vaultName: it.vaultName,
          itemIndex: idx,
          name: it.name,
          kind: it.kind,
          tags: it.tags,
          hasTotp: it.hasTotp,
          passkeyCount: it.passkeyCount,
          attachmentCount: it.attachmentCount,
        })),
        securityReminder: stagedImports.get(previewId)!.securityReminder,
      };
    },

    async commitImport(
      previewId: string,
      defaultPolicy: ImportConflictPolicy,
      overrides: ImportOverrideInput[],
    ): Promise<ImportApplyReport> {
      requireUnlocked();
      const batch = stagedImports.get(previewId);
      if (!batch) throw new Error(`not found: staged import ${previewId}`);
      stagedImports.delete(previewId);

      const createdVaults: string[] = [];
      let writtenItems = 0;
      let skippedItems = 0;
      let mergedItems = 0;

      for (const it of batch.parsedItems) {
        let targetVault = (vaultsByDid[activeDid] ?? []).find(
          (v) => v.name.toLowerCase() === it.vaultName.toLowerCase(),
        );
        if (!targetVault) {
          targetVault = {
            vault: `at:space/${activeDid}/academy.rawkode.dern.vault/${it.vaultName.toLowerCase().replace(/[^a-z0-9]+/g, '-')}`,
            name: it.vaultName,
            epoch: 1,
            role: 'owner',
            itemCount: 0,
            trashedCount: 0,
            archivedCount: 0,
            conflictCount: 0,
            expiredGrantCount: 0,
            revocationAlertCount: 0,
            hasConfig: true,
            warnings: [],
          };
          vaultsByDid[activeDid] = [...(vaultsByDid[activeDid] ?? []), targetVault];
          createdVaults.push(it.vaultName);
        }

        const existing = items.find(
          (e) =>
            !e.trashed &&
            e.vault === targetVault!.vault &&
            e.name.toLowerCase() === it.name.toLowerCase(),
        );
        const ov = overrides.find(
          (o) => o.vaultName === it.vaultName && o.itemName === it.name,
        );
        const policy = ov?.policy ?? defaultPolicy;

        if (existing) {
          if (policy === 'skip') {
            skippedItems += 1;
            continue;
          }
          if (policy === 'merge') {
            mergedItems += 1;
            writtenItems += 1;
            for (const u of it.urls) {
              if (!existing.urls.some((eu) => eu.url === u.url)) existing.urls.push(u);
            }
            for (const t of it.tags) {
              if (!existing.tags.includes(t)) existing.tags.push(t);
            }
            existing.version += 1;
            continue;
          }
          if (policy === 'overwrite') {
            existing.fields = { ...it.fields };
            existing.notes = it.notes;
            existing.tags = [...it.tags];
            existing.urls = [...it.urls];
            existing.version += 1;
            writtenItems += 1;
            continue;
          }
        }

        const finalName = existing && policy === 'rename' ? `${it.name} (imported)` : it.name;
        items.push({
          vault: targetVault.vault,
          vaultName: targetVault.name,
          itemId: randomPreviewId('item'),
          name: finalName,
          kind: it.kind,
          version: 1,
          fields: { ...it.fields },
          notes: it.notes,
          tags: [...it.tags],
          favorite: false,
          archived: false,
          trashed: false,
          needsRotation: false,
          urls: [...it.urls],
          sections: [],
          passkeys: [],
          attachments: [],
          createdAt: Math.floor(Date.now() / 1000),
          updatedAt: Math.floor(Date.now() / 1000),
          deletedAt: null,
          history: [],
        });
        targetVault.itemCount += 1;
        writtenItems += 1;
      }

      return {
        createdVaults,
        writtenItems,
        skippedItems,
        mergedItems,
        uploadedAttachments: 0,
        importedPasskeys: batch.parsedItems.reduce((s, x) => s + x.passkeyCount, 0),
        warnings: batch.warnings,
      };
    },

    async cancelImport(previewId: string) {
      requireUnlocked();
      stagedImports.delete(previewId);
    },

    async inspectDernBackup(dataB64: string): Promise<BackupHeader> {
      const ts = Math.floor(Date.now() / 1000);
      if (dataB64) {
        try {
          const parsed = JSON.parse(decodeBase64ToText(dataB64)) as {
            header?: BackupHeader;
          };
          if (parsed.header) return parsed.header;
        } catch {
          // Fall through to default preview header
        }
      }
      return {
        format: 'dern-backup',
        version: 1,
        createdAt: ts,
        accountDid: activeDid,
        kdf: 'argon2id-v19',
        mCost: 65536,
        tCost: 3,
        pCost: 1,
        cipher: 'xchacha20-poly1305',
      };
    },

    async exportDernBackup(reauth: ReauthInput, backupPassword: string): Promise<BackupExportSummary> {
      requireUnlocked();
      if (reauth.kind === 'passphrase' && !reauth.passphrase) {
        throw new Error('Enter your keyring passphrase to export a backup');
      }
      if (!backupPassword) throw new Error('backup password must not be empty');
      const ts = Math.floor(Date.now() / 1000);
      const activeVaults = vaultsByDid[activeDid] ?? [];
      const vaultIds = new Set(activeVaults.map((v) => v.vault));
      const exportVaults = activeVaults.map((v) => ({
        name: v.name,
        items: items
          .filter((i) => i.vault === v.vault && !i.trashed)
          .map((i) => ({
            name: i.name,
            kind: i.kind,
            fields: i.fields,
            notes: i.notes,
            tags: i.tags,
          })),
      }));
      const header: BackupHeader = {
        format: 'dern-backup',
        version: 1,
        createdAt: ts,
        accountDid: activeDid,
        kdf: 'argon2id-v19',
        mCost: 65536,
        tCost: 3,
        pCost: 1,
        cipher: 'xchacha20-poly1305',
      };
      const payload = JSON.stringify({ header, vaults: exportVaults });
      const count = items.filter((i) => vaultIds.has(i.vault) && !i.trashed).length;
      return {
        did: activeDid,
        createdAt: ts,
        savedPath: `/Users/alice/.dern/backups/dern-backup-${ts}.dern-backup`,
        sizeBytes: payload.length,
        vaultCount: activeVaults.length,
        itemCount: count,
        attachmentCount: 0,
        warnings: [],
      };
    },

    async restoreDernBackup(
      backupPassword: string,
      defaultPolicy: ImportConflictPolicy,
      newVaultPersonal: boolean,
      dataB64: string,
    ): Promise<ImportApplyReport> {
      requireUnlocked();
      if (!backupPassword) throw new Error('backup password must not be empty');
      const preview = await this.previewImport({
        format: 'dernBackup',
        dataB64,
        password: backupPassword,
      });
      return this.commitImport(preview.previewId, defaultPolicy, [], newVaultPersonal, false);
    },

    async startOauthSignIn(handle: string): Promise<SignInSession> {
      const clean = handle.trim().replace(/^@/, '');
      if (!clean) {
        throw new Error('enter an ATProto handle or DID');
      }
      const sessionId = randomPreviewId('signin');
      const did = clean.startsWith('did:') ? clean : 'did:plc:personal001';
      const session: SignInSession = {
        sessionId,
        handle: clean,
        did,
        pds: 'https://bsky.social',
        authUrl: `https://bsky.social/oauth/authorize?client_id=http://localhost&state=${sessionId}`,
        state: 'awaitingCallback',
        accountExists: null,
        rootFingerprint: null,
        activeDeviceCount: null,
        error: null,
      };
      signInSessions.set(sessionId, session);
      return { ...session };
    },

    async signInStatus(sessionId: string): Promise<SignInSession> {
      const s = signInSessions.get(sessionId);
      if (!s) throw new Error(`not found: sign-in session ${sessionId}`);
      if (s.state === 'awaitingCallback') {
        s.state = 'authenticated';
        s.authUrl = null;
        s.accountExists = existingAccount;
        s.rootFingerprint = existingAccount
          ? '8f3c91a4d2b077e12a4b5c6d7e8f9a0b1c2d3e4f5a6b7c8d9e0f1a2b3c4d5e6f'
          : null;
        s.activeDeviceCount = existingAccount ? 2 : null;
      }
      return { ...s };
    },

    async submitOauthCallback(sessionId: string, callbackUrl: string): Promise<SignInSession> {
      const s = signInSessions.get(sessionId);
      if (!s) throw new Error(`not found: sign-in session ${sessionId}`);
      if (!callbackUrl.includes('code=')) {
        throw new Error('redirect URL must contain code and state query parameters');
      }
      s.state = 'authenticated';
      s.authUrl = null;
      s.accountExists = existingAccount;
      s.rootFingerprint = existingAccount
        ? '8f3c91a4d2b077e12a4b5c6d7e8f9a0b1c2d3e4f5a6b7c8d9e0f1a2b3c4d5e6f'
        : null;
      s.activeDeviceCount = existingAccount ? 2 : null;
      return { ...s };
    },

    async cancelOauthSignIn(sessionId: string): Promise<SignInSession> {
      const s = signInSessions.get(sessionId);
      if (!s) throw new Error(`not found: sign-in session ${sessionId}`);
      s.state = 'cancelled';
      s.authUrl = null;
      return { ...s };
    },

    async openExternalUrl(url: string): Promise<void> {
      if (!url.startsWith('https://') && !url.startsWith('http://127.0.0.1') && !url.startsWith('http://localhost')) {
        throw new Error('refusing unsafe URL scheme');
      }
    },

    async openSavedFilesFolder(folder: SavedFilesFolder): Promise<string> {
      return `/Users/alice/.dern/${folder}`;
    },

    async onboardingInitPasskey(input: OnboardingInitInput): Promise<OnboardingInitResult> {
      const s = signInSessions.get(input.signInSessionId);
      if (!s || s.state !== 'authenticated') {
        throw new Error('ATProto OAuth sign-in has not completed yet');
      }
      if (input.keyringPassphrase.length < 8) {
        throw new Error('Local Keyring Passphrase must be at least 8 characters');
      }
      const did = s.did ?? 'did:plc:personal001';
      if (!profiles.some((p) => p.did === did)) {
        profiles.push({
          did,
          label: s.handle,
          handle: s.handle,
          state: 'active',
          deviceId: 'dev-desktop-new',
          active: true,
          hasSession: true,
        });
      }
      if (!vaultsByDid[did]) {
        vaultsByDid[did] = vaultsByDid['did:plc:personal001'] ?? [];
      }
      activeDid = did;
      keyringExists = true;
      unlocked = true;
      lastLockReason = null;
      signInSessions.delete(input.signInSessionId);
      const fp = '8f3c91a4d2b077e12a4b5c6d7e8f9a0b1c2d3e4f5a6b7c8d9e0f1a2b3c4d5e6f';
      return {
        status: currentStatus(),
        trustAnchor: `${did}#${fp}`,
      };
    },

    async onboardingRecover(input: OnboardingRecoverInput): Promise<OnboardingRecoverResult> {
      const s = signInSessions.get(input.signInSessionId);
      if (!s || s.state !== 'authenticated') {
        throw new Error('ATProto OAuth sign-in has not completed yet');
      }
      if (input.keyringPassphrase.length < 8) throw new Error('Local passphrase too short');
      const did = s.did ?? 'did:plc:personal001';
      activeDid = did;
      keyringExists = true;
      unlocked = true;
      lastLockReason = null;
      signInSessions.delete(input.signInSessionId);
      return {
        status: currentStatus(),
        failedVaults: [],
      };
    },

    async onboardingStartPairing(input: OnboardingPairInput): Promise<PairingSession> {
      const s = signInSessions.get(input.signInSessionId);
      if (!s || s.state !== 'authenticated') {
        throw new Error('ATProto OAuth sign-in has not completed yet');
      }
      if (input.keyringPassphrase.length < 8) {
        throw new Error('keyring passphrase must be at least 8 characters');
      }
      const sessionId = randomPreviewId('pair-jn');
      onboardingPairingIds.add(sessionId);
      const pairing: PairingSession = {
        sessionId,
        mode: 'joiner',
        state: 'AwaitingApproval',
        ticket: input.ticket ? null : `dernpair:joiner-${sessionId}`,
        qrSvg: input.ticket ? null : SAMPLE_QR_SVG,
        sasCode: '4829 1037',
        peerDeviceName: input.deviceName,
        peerDeviceKind: 'full',
        peerDeviceId: null,
        error: null,
      };
      pairingSessions[sessionId] = pairing;
      return pairing;
    },
  };
}
