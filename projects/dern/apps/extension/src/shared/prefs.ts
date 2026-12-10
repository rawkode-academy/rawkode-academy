import type { StorageAreaLike } from "./browserApi.js";

/**
 * Non-secret extension preferences and pairing metadata ONLY.
 *
 * SECURITY INVARIANT: `chrome.storage` (and browser storage in general) NEVER
 * holds vault keys, master passphrases, device keys, NMH session keys, SAS codes,
 * passwords, TOTP secrets, or decrypted vault items.
 */

export interface ExtensionPrefs {
  autoCopyTotp: boolean;
  showInlineIcons: boolean;
  defaultVault: string | null;
}

export interface EphemeralPairingStatus {
  sessionId: string | null;
  origin: string | null;
  paired: boolean;
  updatedAt: number;
}

export const DEFAULT_PREFS: ExtensionPrefs = {
  autoCopyTotp: true,
  showInlineIcons: true,
  defaultVault: null
};

const PREFS_STORAGE_KEY = "dern.uiPrefs.v1";
const PAIRING_STATUS_KEY = "dern.pairingStatus.v1";

const ALLOWED_NON_SECRET_KEYS = new Set([
  "autoCopyTotp",
  "showInlineIcons",
  "defaultVault",
  "sessionId",
  "origin",
  "paired",
  "updatedAt"
]);

const FORBIDDEN_KEY_PATTERN =
  /^(totp|items)$|(password|passphrase|secret|totpSecret|totpUri|privateKey|vaultKey|deviceKey|c2s|s2c|sasCode|kemKey|kemSeed|decrypted)/i;

function assertNoSecretKeys(obj: unknown, path = "root"): void {
  if (!obj || typeof obj !== "object") return;
  if (Array.isArray(obj)) {
    obj.forEach((entry, i) => assertNoSecretKeys(entry, `${path}[${i}]`));
    return;
  }
  for (const [k, v] of Object.entries(obj as Record<string, unknown>)) {
    if (!ALLOWED_NON_SECRET_KEYS.has(k) && FORBIDDEN_KEY_PATTERN.test(k)) {
      throw new Error(
        `Security violation: forbidden secret-like key "${path}.${k}" cannot be persisted in browser storage`
      );
    }
    assertNoSecretKeys(v, `${path}.${k}`);
  }
}

export function sanitizePrefsInput(
  raw: Partial<ExtensionPrefs> | Record<string, unknown> | null | undefined
): ExtensionPrefs {
  assertNoSecretKeys(raw ?? {});
  const obj = (raw ?? {}) as Record<string, unknown>;
  return {
    autoCopyTotp: typeof obj.autoCopyTotp === "boolean" ? obj.autoCopyTotp : DEFAULT_PREFS.autoCopyTotp,
    showInlineIcons:
      typeof obj.showInlineIcons === "boolean" ? obj.showInlineIcons : DEFAULT_PREFS.showInlineIcons,
    defaultVault:
      typeof obj.defaultVault === "string" && obj.defaultVault.trim().length > 0
        ? obj.defaultVault.trim()
        : null
  };
}

export class NonSecretPrefsStore {
  private readonly storage: StorageAreaLike | null;
  private memoryFallback: Record<string, unknown> = {};

  constructor(storage?: StorageAreaLike | null) {
    this.storage = storage ?? null;
  }

  async loadPrefs(): Promise<ExtensionPrefs> {
    try {
      const data = this.storage
        ? await this.storage.get(PREFS_STORAGE_KEY)
        : this.memoryFallback;
      const raw = data[PREFS_STORAGE_KEY] as Record<string, unknown> | undefined;
      return sanitizePrefsInput(raw);
    } catch {
      return { ...DEFAULT_PREFS };
    }
  }

  async savePrefs(patch: Partial<ExtensionPrefs>): Promise<ExtensionPrefs> {
    assertNoSecretKeys(patch);
    const current = await this.loadPrefs();
    const next = sanitizePrefsInput({ ...current, ...patch });
    assertNoSecretKeys(next);
    if (this.storage) {
      await this.storage.set({ [PREFS_STORAGE_KEY]: next });
    } else {
      this.memoryFallback[PREFS_STORAGE_KEY] = next;
    }
    return next;
  }

  async loadPairingStatus(): Promise<EphemeralPairingStatus | null> {
    const data = this.storage
      ? await this.storage.get(PAIRING_STATUS_KEY)
      : this.memoryFallback;
    const raw = data[PAIRING_STATUS_KEY] as Record<string, unknown> | undefined;
    if (!raw) return null;
    assertNoSecretKeys(raw);
    return {
      sessionId: typeof raw.sessionId === "string" ? raw.sessionId : null,
      origin: typeof raw.origin === "string" ? raw.origin : null,
      paired: Boolean(raw.paired),
      updatedAt: typeof raw.updatedAt === "number" ? raw.updatedAt : 0
    };
  }

  async savePairingStatus(status: EphemeralPairingStatus): Promise<void> {
    const clean: EphemeralPairingStatus = {
      sessionId: status.sessionId,
      origin: status.origin,
      paired: Boolean(status.paired),
      updatedAt: status.updatedAt
    };
    assertNoSecretKeys(clean);
    if (this.storage) {
      await this.storage.set({ [PAIRING_STATUS_KEY]: clean });
    } else {
      this.memoryFallback[PAIRING_STATUS_KEY] = clean;
    }
  }

  async clearPairingStatus(): Promise<void> {
    if (this.storage) {
      await this.storage.remove(PAIRING_STATUS_KEY);
    } else {
      delete this.memoryFallback[PAIRING_STATUS_KEY];
    }
  }
}
