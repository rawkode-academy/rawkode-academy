/**
 * Wire protocol types matching `crates/dern-agent/src/protocol.rs`,
 * `crates/dern-agent/src/error.rs`, and `crates/dern-core/src/item.rs`
 * byte-for-byte.
 */

export const NMH_HOST_NAME = "academy.rawkode.dern";
export const NMH_PROTOCOL_VERSION = 2;
export const MAX_NMH_FRAME_BYTES = 1024 * 1024;

export type AgentErrorCode =
  | "locked"
  | "unauthorized"
  | "notFound"
  | "invalidRequest"
  | "unsupported"
  | "pairingRequired"
  | "actionDenied"
  | "conflict"
  | "protocol"
  | "internal";

export type LockReason =
  | "manual"
  | "idleTimeout"
  | "sleepJump"
  | "osSleep"
  | "osScreenLock"
  | "shutdown";

export type UrlMatchMode = "domain" | "host" | "exact" | "startsWith" | "never";

export interface UrlBinding {
  url: string;
  mode: UrlMatchMode;
  label?: string | null;
}

export type CustomFieldKind =
  | "concealed"
  | "text"
  | "url"
  | "email"
  | "totp"
  | "date"
  | "monthYear"
  | "phone"
  | "address"
  | "reference";

export interface CustomField {
  label: string;
  value: string;
  kind: CustomFieldKind;
}

export interface CustomSection {
  title: string;
  fields: CustomField[];
}

export interface AgentStatus {
  unlocked: boolean;
  activeDid: string | null;
  activeLabel: string | null;
  profileCount: number;
  idleTtlSecs: number;
  idleRemainingSecs: number | null;
  lastLockReason: LockReason | null;
  pairedNmhSessions: number;
  socketPath: string;
  version: string;
}

export interface ProfileInfo {
  did: string;
  label: string;
  active: boolean;
  state: string;
  deviceId: string | null;
  hasSession: boolean;
}

export interface VaultSummary {
  vault: string;
  name: string;
  epoch: number;
  role: string | null;
  itemCount: number;
}

export interface ItemSearchResult {
  vault: string;
  itemId: string;
  name: string;
  kind: string;
  tags: string[];
  urls: string[];
  favorite: boolean;
  archived: boolean;
  trashed: boolean;
  hasTotp: boolean;
  updatedAt: number;
  needsRotation?: boolean;
  weakPassword?: boolean;
  insecureUrl?: boolean;
}

export interface ItemDetail {
  vault: string;
  itemId: string;
  name: string;
  kind: string;
  version: number;
  fields: Record<string, string>;
  evaluated: unknown;
  notes: string | null;
  tags: string[];
  favorite: boolean;
  archived: boolean;
  needsRotation: boolean;
  urls: UrlBinding[];
  sections: CustomSection[];
}

export interface PutItemPayload {
  /** The item to update and the version it was read at; absent for a new item. */
  replaces?: { itemId: string; version: number } | null;
  name: string;
  kind: string;
  fields: Record<string, string>;
  notes?: string | null;
  tags?: string[];
  favorite?: boolean;
  archived?: boolean;
  urls?: UrlBinding[];
  sections?: CustomSection[];
}

export interface TotpResult {
  code: string;
  period: number;
  remaining: number;
}

export interface PasskeyCreatePayload {
  rpId: string;
  rpName?: string | null;
  userName: string;
  userDisplayName?: string | null;
  userHandleB64: string;
  challengeB64: string;
  origin: string;
  alg?: number | null;
  excludeCredentials?: string[];
  targetLoginName?: string | null;
}

export interface PasskeyCreatedResult {
  vault: string;
  itemId: string;
  credentialIdB64: string;
  rpId: string;
  attestationObjectB64: string;
  clientDataJsonB64: string;
  authenticatorDataB64: string;
  publicKeySpkiB64: string;
  alg: number;
}

export interface PasskeyAssertionPayload {
  rpId: string;
  origin: string;
  challengeB64: string;
  allowCredentials?: string[];
  itemId?: string | null;
}

export interface PasskeyAssertionResult {
  vault: string;
  itemId: string;
  credentialIdB64: string;
  userHandleB64: string;
  authenticatorDataB64: string;
  clientDataJsonB64: string;
  signatureB64: string;
  signCount: number;
}

export type UnlockMethod =
  | { kind: "passphrase"; passphrase: string }
  | { kind: "deviceKey"; key_b64: string }
  | { kind: "systemProtector" };

export type NmhWireMessage =
  | {
      type: "hello";
      version: number;
      origin: string;
      client_nonce_commitment_b64: string;
      client_kem_pub_b64: string;
    }
  | {
      type: "serverHello";
      version: number;
      session_id: string;
      server_nonce_b64: string;
      kem_enc_b64: string;
      kem_ct_b64: string;
      pairing_required: boolean;
    }
  | {
      type: "revealNonce";
      session_id: string;
      client_nonce_b64: string;
    }
  | {
      type: "nonceAccepted";
      session_id: string;
    }
  | {
      type: "confirmPairing";
      session_id: string;
      sas_code: string;
    }
  | {
      type: "encrypted";
      session_id: string;
      seq: number;
      nonce_b64: string;
      ct_b64: string;
    }
  | {
      type: "error";
      code: AgentErrorCode;
      message: string;
    };

export type AgentRequest =
  | { op: "status" }
  | {
      op: "unlock";
      method: UnlockMethod;
      profile_did?: string | null;
      idle_ttl_secs?: number | null;
    }
  | { op: "lock" }
  | { op: "listProfiles" }
  | { op: "switchProfile"; did: string }
  | { op: "listVaults" }
  | {
      op: "searchItems";
      vault?: string | null;
      query: string;
      include_archived?: boolean;
      include_trashed?: boolean;
    }
  | { op: "getItem"; vault: string; name_or_id: string }
  | { op: "putItem"; vault: string; item: PutItemPayload }
  | { op: "getTotp"; vault: string; name_or_id: string }
  | { op: "copySecret"; text: string }
  | { op: "createPasskey"; vault: string; request: PasskeyCreatePayload }
  | { op: "getPasskeyAssertion"; vault?: string | null; request: PasskeyAssertionPayload };

export type AgentResponse =
  | { status: "ok" }
  | ({ status: "status" } & AgentStatus)
  | { status: "profiles"; profiles: ProfileInfo[]; active_did: string | null }
  | { status: "vaults"; vaults: VaultSummary[] }
  | { status: "searchResults"; items: ItemSearchResult[] }
  | ({ status: "item" } & ItemDetail)
  | { status: "itemSaved"; vault: string; item_id: string; version: number }
  | ({ status: "totp" } & TotpResult)
  | ({ status: "passkeyCreated" } & PasskeyCreatedResult)
  | ({ status: "passkeyAssertion" } & PasskeyAssertionResult)
  | { status: "error"; code: AgentErrorCode; message: string };

export class AgentProtocolError extends Error {
  readonly code: AgentErrorCode;
  constructor(code: AgentErrorCode, message: string) {
    super(message);
    this.name = "AgentProtocolError";
    this.code = code;
  }
}

export interface SessionConnectionState {
  connected: boolean;
  paired: boolean;
  pairingRequired: boolean;
  sessionId: string | null;
  sasCode: string | null;
  origin: string | null;
  lastError: string | null;
  agentStatus: AgentStatus | null;
}

export interface ExtensionMatchSummary {
  vault: string;
  itemId: string;
  name: string;
  kind: string;
  hasTotp: boolean;
  usernameHint?: string | null;
  urls: string[];
}

export interface PasskeyOptionSummary {
  vault: string;
  itemId: string;
  name: string;
  rpId: string;
  userName: string;
  credentialIdB64: string;
}

export interface PendingSavePreview {
  origin: string;
  url: string;
  username: string;
  existingMatch: {
    vault: string;
    itemId: string;
    name: string;
    hasTotp: boolean;
    hasNotes: boolean;
    sectionCount: number;
  } | null;
  writableVaults: VaultSummary[];
}

/**
 * Runtime messages exchanged between Popup / Content Scripts and Background Service Worker.
 * Note: `sender.url` / `sender.frameId` on the background listener ALWAYS overrides
 * any frame location claims; content scripts never supply trusted origins for other frames.
 */
export type BgRequest =
  | { kind: "bg.getState" }
  | { kind: "bg.reconnect" }
  | { kind: "bg.checkPairing" }
  | { kind: "bg.confirmPairing"; sasCode: string }
  | { kind: "bg.unlockWithProtector"; profileDid?: string | null }
  | { kind: "bg.unlockWithPassphrase"; passphrase: string; profileDid?: string | null }
  | { kind: "bg.lock" }
  | { kind: "bg.listVaults" }
  | { kind: "bg.listProfiles" }
  | { kind: "bg.switchProfile"; did: string }
  | { kind: "bg.searchItems"; query: string; vault?: string | null }
  | { kind: "bg.getItem"; vault: string; nameOrId: string }
  | { kind: "bg.getTotp"; vault: string; nameOrId: string }
  | { kind: "bg.copySecret"; text: string }
  | { kind: "bg.getPrefs" }
  | { kind: "bg.setPrefs"; prefs: Partial<{ autoCopyTotp: boolean; showInlineIcons: boolean; defaultVault: string | null }> }
  | { kind: "bg.getFrameMatches"; pageUrl: string; includeCardsAndIdentities?: boolean }
  | {
      kind: "bg.getItemForFill";
      vault: string;
      itemId: string;
      pageUrl: string;
      /** For a card or identity: the token of the user's approved confirmation. */
      confirmationToken?: string;
    }
  | {
      kind: "bg.requestCardOrIdentityFill";
      pageUrl: string;
      vault: string;
      itemId: string;
      /** Labels of the fields the frame will fill, shown to the user. */
      fields: string[];
    }
  | { kind: "bg.getFillConfirmation"; token: string }
  | { kind: "bg.answerFillConfirmation"; token: string; approved: boolean }
  | { kind: "bg.getTotpForFill"; vault: string; itemId: string; pageUrl: string }
  | { kind: "bg.copyTotpForFill"; vault: string; itemId: string; pageUrl: string }
  | {
      kind: "bg.stageCredentialSave";
      pageUrl: string;
      username: string;
      password: string;
      /** False when the page, not the user or Dern, put the username in the field. */
      usernameFromUser?: boolean;
    }
  | { kind: "bg.getPendingSave"; pageUrl: string }
  | { kind: "bg.commitPendingSave"; pageUrl: string; targetVault: string; mode: "update" | "create"; customName?: string }
  | { kind: "bg.dismissPendingSave" }
  | { kind: "bg.lookupPasskeysForRp"; rpId: string; pageUrl: string; allowCredentials: string[] }
  | {
      kind: "bg.createPasskey";
      pageUrl: string;
      vault?: string | null;
      request: Omit<PasskeyCreatePayload, "origin">;
    }
  | {
      kind: "bg.getPasskeyAssertion";
      pageUrl: string;
      vault?: string | null;
      request: Omit<PasskeyAssertionPayload, "origin">;
    }
  | { kind: "bg.triggerActiveTabFill"; vault: string; itemId: string }
  | { kind: "bg.fillGeneratedInActiveTab"; value: string }
  | { kind: "bg.getTabWatchtowerRisks"; pageUrl?: string };

/** What the fill confirmation page shows the user. */
export interface FillConfirmationDetails {
  itemName: string;
  itemKind: string;
  origin: string;
  fields: string[];
}
