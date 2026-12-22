import {
  matchesItemForOrigin,
  parseStrictPageOrigin,
  resolveIsolatedFrameOrigin,
  validateWebAuthnRpAndOrigin
} from "../shared/origin.js";
import { NonSecretPrefsStore, type ExtensionPrefs } from "../shared/prefs.js";
import {
  AgentProtocolError,
  type AgentRequest,
  type AgentResponse,
  type BgRequest,
  type ExtensionMatchSummary,
  type ItemDetail,
  type ItemSearchResult,
  type PasskeyOptionSummary,
  type PendingSavePreview,
  type PutItemPayload,
  type SessionConnectionState,
  type TotpResult,
  type VaultSummary
} from "../shared/protocol.js";
import { buildPutPayloadForSave, findMatchingExistingLogin, unusedItemName } from "../shared/saveMerge.js";
import {
  summarizeTabWatchtowerRisks,
  type TabWatchtowerRiskSummary
} from "../shared/watchtower.js";

export interface AgentRpcClient {
  connect(): Promise<SessionConnectionState>;
  disconnect(): void;
  getState(): SessionConnectionState;
  syncStatus(): Promise<SessionConnectionState>;
  confirmPairingOnWire(sasCode: string): Promise<boolean>;
  call(req: AgentRequest): Promise<AgentResponse>;
  onStateChange(cb: (state: SessionConnectionState) => void): () => void;
}

export interface TrustedSenderContext {
  isExtensionPage: boolean;
  /**
   * True for the extension's fill confirmation page (`fillConfirm.html`), which
   * runs in an extension process inside a tab. It may only answer the
   * confirmation it was opened for; it is not an `isExtensionPage`.
   */
  isFillConfirmationPage?: boolean;
  senderUrl?: string;
  tabId?: number;
  frameId?: number;
}

interface PendingSaveEntry {
  tabId: number;
  frameId: number;
  origin: string;
  url: string;
  username: string;
  /** False when the page set the username; see `findMatchingExistingLogin`. */
  usernameFromUser: boolean;
  password: string;
  expiresAt: number;
}

const SAVE_TTL_MS = 60_000;
/**
 * How long a frame may ask to fill a card or identity from the suggestion list
 * it was last shown. Asking releases nothing; it only opens a confirmation.
 */
const CARD_AND_IDENTITY_OFFER_TTL_MS = 15 * 60_000;
/** How long the user has to answer a fill confirmation. */
const FILL_CONFIRMATION_TTL_MS = 5 * 60_000;
/** How long the frame has to collect an item once the user approved it. */
const APPROVED_FILL_TTL_MS = 60_000;
const MAXIMUM_CONFIRMATION_FIELDS = 24;
const MAXIMUM_CONFIRMATION_FIELD_LENGTH = 40;

/**
 * The cards and identities one frame was shown in its last suggestion list.
 * Cards and identities have no origin binding, so a frame may only ask to fill
 * an item it was offered, from the origin it was offered on.
 */
interface CardAndIdentityOffer {
  origin: string;
  itemKeys: Set<string>;
  expiresAt: number;
}

/**
 * A card or identity fill waiting for, or approved by, the user in the
 * extension's confirmation page. Cards and identities are released only on an
 * approval made there: that page runs in an extension process, so neither the
 * web page nor a compromised renderer or content script can click it for the
 * user, and it lists the fields that will be filled.
 */
interface FillConfirmation {
  tabId: number;
  frameId: number;
  origin: string;
  vault: string;
  itemId: string;
  itemName: string;
  itemKind: string;
  fields: string[];
  approved: boolean;
  expiresAt: number;
}
const ITEM_UNAVAILABLE_FOR_ORIGIN = "item is not available to this origin";

function randomConfirmationToken(): string {
  const bytes = new Uint8Array(32);
  globalThis.crypto.getRandomValues(bytes);
  return Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");
}

export class ExtensionBackgroundRouter {
  private readonly client: AgentRpcClient;
  private readonly prefsStore: NonSecretPrefsStore;
  private readonly activeTabSender?: (tabId: number, message: unknown) => Promise<unknown>;
  private readonly activeTabQuery?: () => Promise<chrome.tabs.Tab | null>;
  private readonly prepareTab?: (tabId: number) => Promise<void>;
  private readonly now: () => number;
  private readonly pendingSaves = new Map<string, PendingSaveEntry>();
  private readonly cardAndIdentityOffers = new Map<string, CardAndIdentityOffer>();
  private readonly fillConfirmations = new Map<string, FillConfirmation>();
  private readonly frameSender?: (tabId: number, frameId: number, message: unknown) => Promise<unknown>;
  private readonly confirmationUrl: (token: string) => string;
  private readonly randomToken: () => string;

  constructor(opts: {
    client: AgentRpcClient;
    prefsStore: NonSecretPrefsStore;
    activeTabSender?: (tabId: number, message: unknown) => Promise<unknown>;
    activeTabQuery?: () => Promise<chrome.tabs.Tab | null>;
    /**
     * Makes sure the tab's top frame has the content script before a fill the
     * user asked for in the popup. Without the all-sites permission no Dern
     * script runs on a page until then.
     */
    prepareTab?: (tabId: number) => Promise<void>;
    /** Sends a message to one frame of a tab. */
    frameSender?: (tabId: number, frameId: number, message: unknown) => Promise<unknown>;
    /** The URL of the fill confirmation page for a token. */
    confirmationUrl?: (token: string) => string;
    randomToken?: () => string;
    now?: () => number;
  }) {
    this.client = opts.client;
    this.prefsStore = opts.prefsStore;
    this.activeTabSender = opts.activeTabSender;
    this.activeTabQuery = opts.activeTabQuery;
    this.prepareTab = opts.prepareTab;
    this.frameSender = opts.frameSender;
    this.confirmationUrl = opts.confirmationUrl ?? ((token) => `fillConfirm.html#${token}`);
    this.randomToken = opts.randomToken ?? randomConfirmationToken;
    this.now = opts.now ?? (() => Date.now());

    this.client.onStateChange((state) => {
      if (!state.connected || state.agentStatus?.unlocked === false) {
        this.wipePendingSaves();
      }
      if (state.sessionId && state.origin) {
        void this.prefsStore
          .savePairingStatus({
            sessionId: state.sessionId,
            origin: state.origin,
            paired: state.paired,
            updatedAt: this.now()
          })
          .catch(() => undefined);
      }
    });
  }

  wipePendingSaves(): void {
    for (const entry of this.pendingSaves.values()) {
      entry.password = "";
      entry.username = "";
    }
    this.pendingSaves.clear();
    this.cardAndIdentityOffers.clear();
    this.fillConfirmations.clear();
  }

  clearTabSaves(tabId: number): void {
    for (const key of this.cardAndIdentityOffers.keys()) {
      if (key.startsWith(`${tabId}:`)) {
        this.cardAndIdentityOffers.delete(key);
      }
    }
    for (const [token, confirmation] of this.fillConfirmations.entries()) {
      if (confirmation.tabId === tabId) {
        this.fillConfirmations.delete(token);
      }
    }
    for (const [key, entry] of this.pendingSaves.entries()) {
      if (entry.tabId === tabId) {
        entry.password = "";
        entry.username = "";
        this.pendingSaves.delete(key);
      }
    }
  }

  private pruneExpiredSaves(): void {
    const t = this.now();
    for (const [key, entry] of this.pendingSaves.entries()) {
      if (entry.expiresAt <= t) {
        entry.password = "";
        entry.username = "";
        this.pendingSaves.delete(key);
      }
    }
  }

  private saveKey(tabId: number, frameId: number): string {
    return `${tabId}:${frameId}`;
  }

  private offerItemKey(vault: string, itemId: string): string {
    return `${vault}\u0000${itemId}`;
  }

  /**
   * True when the frame's current suggestion list, still valid and shown on
   * this origin, offered the item. Checking does not use the offer up: the
   * user may open the list, cancel a confirmation and choose again.
   */
  private wasOfferedCardOrIdentity(
    sender: TrustedSenderContext,
    origin: string,
    vault: string,
    itemId: string
  ): boolean {
    if (typeof sender.tabId !== "number" || typeof sender.frameId !== "number") {
      return false;
    }
    const offer = this.cardAndIdentityOffers.get(this.saveKey(sender.tabId, sender.frameId));
    return Boolean(
      offer &&
        offer.origin === origin &&
        offer.expiresAt > this.now() &&
        offer.itemKeys.has(this.offerItemKey(vault, itemId))
    );
  }

  /**
   * Redeems (and so consumes) the user's approval to fill one card or identity
   * into this frame. Returns false unless the user approved exactly this item
   * for this frame and origin, in the confirmation page, and it is still fresh.
   */
  private redeemApprovedFill(
    sender: TrustedSenderContext,
    origin: string,
    vault: string,
    itemId: string,
    token: string | undefined
  ): boolean {
    if (!token || typeof sender.tabId !== "number" || typeof sender.frameId !== "number") {
      return false;
    }
    const confirmation = this.fillConfirmations.get(token);
    if (
      !confirmation ||
      !confirmation.approved ||
      confirmation.tabId !== sender.tabId ||
      confirmation.frameId !== sender.frameId ||
      confirmation.origin !== origin ||
      confirmation.vault !== vault ||
      confirmation.itemId !== itemId
    ) {
      return false;
    }
    this.fillConfirmations.delete(token);
    return confirmation.expiresAt > this.now();
  }

  /** The confirmation the confirmation page in `sender`'s tab is answering. */
  private confirmationForPage(sender: TrustedSenderContext, token: string): FillConfirmation {
    if (!sender.isFillConfirmationPage) {
      throw new AgentProtocolError("unauthorized", "only the fill confirmation page may answer it");
    }
    const confirmation = typeof token === "string" ? this.fillConfirmations.get(token) : undefined;
    if (
      !confirmation ||
      confirmation.approved ||
      confirmation.tabId !== sender.tabId ||
      confirmation.expiresAt <= this.now()
    ) {
      throw new AgentProtocolError("notFound", "this fill confirmation has expired");
    }
    return confirmation;
  }

  private sendToFrame(tabId: number, frameId: number, message: unknown): Promise<unknown> {
    if (!this.frameSender) {
      return Promise.reject(new AgentProtocolError("unsupported", "frame messaging unavailable"));
    }
    return this.frameSender(tabId, frameId, message);
  }

  /**
   * Copies a secret through the agent, which keeps it out of clipboard
   * histories and wipes it after a short time and on every lock. The browser's
   * own clipboard API can do neither, so it is never used for a secret.
   */
  private async copySecret(text: string): Promise<void> {
    const resp = await this.client.call({ op: "copySecret", text });
    if (resp.status !== "ok") {
      throw new AgentProtocolError("protocol", `unexpected response to copySecret: ${resp.status}`);
    }
  }

  /** The live code of a login that matches the calling frame's origin. */
  private async getTotpForFrame(
    msg: { vault: string; itemId: string; pageUrl: string },
    sender: TrustedSenderContext
  ): Promise<TotpResult> {
    const iso = resolveIsolatedFrameOrigin(sender.senderUrl, msg.pageUrl);
    if (!iso.ok) {
      throw new AgentProtocolError("unauthorized", iso.reason);
    }
    await this.ensureUnlockedAndPaired();
    const detail = await this.getItemDetailForFrame(msg.vault, msg.itemId);
    if (!detail || !matchesItemForOrigin(iso.page.hrefWithoutHash, detail)) {
      throw new AgentProtocolError("unauthorized", ITEM_UNAVAILABLE_FOR_ORIGIN);
    }
    const resp = await this.client.call({
      op: "getTotp",
      vault: msg.vault,
      name_or_id: msg.itemId
    });
    if (resp.status !== "totp") {
      throw new AgentProtocolError("protocol", `unexpected response to getTotp: ${resp.status}`);
    }
    return resp;
  }

  private requireExtensionPage(sender: TrustedSenderContext): void {
    if (!sender.isExtensionPage) {
      throw new AgentProtocolError(
        "unauthorized",
        "operation is restricted to trusted extension pages"
      );
    }
  }

  private async ensureUnlockedAndPaired(): Promise<void> {
    const st = this.client.getState();
    if (!st.connected) {
      await this.client.connect();
    }
    const updated = this.client.getState();
    if (updated.pairingRequired) {
      throw new AgentProtocolError(
        "pairingRequired",
        "Confirm the 6-digit SAS code in Dern Desktop App to pair this browser session"
      );
    }
    if (updated.agentStatus && !updated.agentStatus.unlocked) {
      throw new AgentProtocolError("locked", "Dern agent is locked");
    }
  }

  private async searchActiveItems(query = "", vault?: string | null): Promise<ItemSearchResult[]> {
    const resp = await this.client.call({
      op: "searchItems",
      vault: vault ?? null,
      query,
      include_archived: false,
      include_trashed: false
    });
    if (resp.status !== "searchResults") {
      throw new AgentProtocolError("protocol", `unexpected response to searchItems: ${resp.status}`);
    }
    return resp.items.filter((i) => !i.archived && !i.trashed);
  }

  private async getItemDetail(vault: string, nameOrId: string): Promise<ItemDetail> {
    const resp = await this.client.call({
      op: "getItem",
      vault,
      name_or_id: nameOrId
    });
    if (resp.status !== "item") {
      throw new AgentProtocolError("protocol", `unexpected response to getItem: ${resp.status}`);
    }
    return resp;
  }

  /**
   * Reads an item a frame asked to fill. A missing item, or one the agent will
   * not give out, is `null`, so the caller reports it like an item bound to
   * another origin. Any other failure (a locked agent, a dropped connection) is
   * not about the item and is reported as itself, by its code only: the
   * agent's message may name the item.
   */
  private async getItemDetailForFrame(vault: string, itemId: string): Promise<ItemDetail | null> {
    try {
      return await this.getItemDetail(vault, itemId);
    } catch (err) {
      const code = err instanceof AgentProtocolError ? err.code : "internal";
      if (code === "notFound" || code === "invalidRequest" || code === "unauthorized") {
        return null;
      }
      throw new AgentProtocolError(code, `Dern could not read the item to fill (${code})`);
    }
  }

  /** The readable logins saved for `pageUrl`. */
  private async loginsForPage(pageUrl: string): Promise<ItemDetail[]> {
    const logins: ItemDetail[] = [];
    for (const hit of await this.searchActiveItems("")) {
      if (
        hit.kind !== "#Login" ||
        !matchesItemForOrigin(pageUrl, { urls: hit.urls, archived: hit.archived, trashed: hit.trashed })
      ) {
        continue;
      }
      try {
        logins.push(await this.getItemDetail(hit.vault, hit.itemId));
      } catch {
        // Ignore unreadable items
      }
    }
    return logins;
  }

  /** Every item name in use in `vault`, archived items included. */
  private async itemNames(vault: string): Promise<string[]> {
    const resp = await this.client.call({
      op: "searchItems",
      vault,
      query: "",
      include_archived: true,
      include_trashed: false
    });
    if (resp.status !== "searchResults") {
      throw new AgentProtocolError("protocol", `unexpected response to searchItems: ${resp.status}`);
    }
    return resp.items.map((item) => item.name);
  }

  private async putItem(vault: string, item: PutItemPayload): Promise<AgentResponse> {
    const resp = await this.client.call({ op: "putItem", vault, item });
    if (resp.status !== "itemSaved") {
      throw new AgentProtocolError("protocol", `unexpected putItem response: ${resp.status}`);
    }
    return resp;
  }

  private async listVaultsInternal(): Promise<VaultSummary[]> {
    const resp = await this.client.call({ op: "listVaults" });
    if (resp.status !== "vaults") {
      throw new AgentProtocolError("protocol", `unexpected response to listVaults: ${resp.status}`);
    }
    return resp.vaults;
  }

  private async resolveWritableVault(preferred?: string | null): Promise<string> {
    const vaults = await this.listVaultsInternal();
    const writable = vaults.filter((v) => v.role === "owner" || v.role === "writer");
    if (writable.length === 0) {
      throw new AgentProtocolError("unauthorized", "no writable vault available");
    }
    if (preferred) {
      const found = writable.find(
        (v) => v.vault === preferred || v.name.toLowerCase() === preferred.toLowerCase()
      );
      if (found) return found.vault;
    }
    const prefs = await this.prefsStore.loadPrefs();
    if (prefs.defaultVault) {
      const found = writable.find(
        (v) =>
          v.vault === prefs.defaultVault || v.name.toLowerCase() === prefs.defaultVault!.toLowerCase()
      );
      if (found) return found.vault;
    }
    return writable[0]!.vault;
  }

  private async findMatchingItemsForUrl(
    pageUrl: string,
    includeCardsAndIdentities: boolean
  ): Promise<ExtensionMatchSummary[]> {
    const all = await this.searchActiveItems("");
    const summaries: ExtensionMatchSummary[] = [];
    for (const hit of all) {
      const isCardOrIdentity = hit.kind === "#CreditCard" || hit.kind === "#Identity";
      if (isCardOrIdentity) {
        if (includeCardsAndIdentities) {
          summaries.push({
            vault: hit.vault,
            itemId: hit.itemId,
            name: hit.name,
            kind: hit.kind,
            hasTotp: hit.hasTotp,
            urls: hit.urls
          });
        }
        continue;
      }
      if (hit.kind === "#Login" && matchesItemForOrigin(pageUrl, { urls: hit.urls, archived: hit.archived, trashed: hit.trashed })) {
        summaries.push({
          vault: hit.vault,
          itemId: hit.itemId,
          name: hit.name,
          kind: hit.kind,
          hasTotp: hit.hasTotp,
          urls: hit.urls
        });
      }
    }
    return summaries;
  }

  async handleMessage(msg: BgRequest, sender: TrustedSenderContext): Promise<unknown> {
    this.pruneExpiredSaves();

    switch (msg.kind) {
      case "bg.getState": {
        this.requireExtensionPage(sender);
        return await this.client.syncStatus();
      }
      case "bg.reconnect": {
        this.requireExtensionPage(sender);
        this.client.disconnect();
        return await this.client.connect();
      }
      case "bg.checkPairing": {
        this.requireExtensionPage(sender);
        const st = await this.client.syncStatus();
        if (st.connected && st.pairingRequired) {
          try {
            await this.client.call({ op: "listVaults" });
          } catch (err) {
            if (!(err instanceof AgentProtocolError && err.code === "pairingRequired")) {
              throw err;
            }
          }
        }
        return this.client.getState();
      }
      case "bg.confirmPairing": {
        this.requireExtensionPage(sender);
        await this.client.confirmPairingOnWire(msg.sasCode);
        return await this.client.syncStatus();
      }
      case "bg.unlockWithProtector": {
        this.requireExtensionPage(sender);
        await this.client.call({
          op: "unlock",
          method: { kind: "systemProtector" },
          profile_did: msg.profileDid ?? null
        });
        return await this.client.syncStatus();
      }
      case "bg.unlockWithPassphrase": {
        this.requireExtensionPage(sender);
        await this.client.call({
          op: "unlock",
          method: { kind: "passphrase", passphrase: msg.passphrase },
          profile_did: msg.profileDid ?? null
        });
        return await this.client.syncStatus();
      }
      case "bg.lock": {
        this.requireExtensionPage(sender);
        this.wipePendingSaves();
        await this.client.call({ op: "lock" });
        return await this.client.syncStatus();
      }
      case "bg.listVaults": {
        this.requireExtensionPage(sender);
        await this.ensureUnlockedAndPaired();
        return await this.listVaultsInternal();
      }
      case "bg.listProfiles": {
        this.requireExtensionPage(sender);
        await this.ensureUnlockedAndPaired();
        const resp = await this.client.call({ op: "listProfiles" });
        if (resp.status !== "profiles") {
          throw new AgentProtocolError("protocol", `unexpected response: ${resp.status}`);
        }
        return resp;
      }
      case "bg.switchProfile": {
        this.requireExtensionPage(sender);
        await this.ensureUnlockedAndPaired();
        this.wipePendingSaves();
        await this.client.call({ op: "switchProfile", did: msg.did });
        return await this.client.syncStatus();
      }
      case "bg.searchItems": {
        this.requireExtensionPage(sender);
        await this.ensureUnlockedAndPaired();
        return await this.searchActiveItems(msg.query, msg.vault);
      }
      case "bg.getItem": {
        this.requireExtensionPage(sender);
        await this.ensureUnlockedAndPaired();
        return await this.getItemDetail(msg.vault, msg.nameOrId);
      }
      case "bg.getTotp": {
        this.requireExtensionPage(sender);
        await this.ensureUnlockedAndPaired();
        const resp = await this.client.call({
          op: "getTotp",
          vault: msg.vault,
          name_or_id: msg.nameOrId
        });
        if (resp.status !== "totp") {
          throw new AgentProtocolError("protocol", `unexpected response: ${resp.status}`);
        }
        return resp;
      }
      case "bg.copySecret": {
        this.requireExtensionPage(sender);
        await this.ensureUnlockedAndPaired();
        await this.copySecret(msg.text);
        return { copied: true };
      }
      case "bg.getPrefs": {
        return await this.prefsStore.loadPrefs();
      }
      case "bg.setPrefs": {
        this.requireExtensionPage(sender);
        return await this.prefsStore.savePrefs(msg.prefs as Partial<ExtensionPrefs>);
      }
      case "bg.triggerActiveTabFill": {
        this.requireExtensionPage(sender);
        await this.ensureUnlockedAndPaired();
        if (!this.activeTabQuery || !this.activeTabSender) {
          throw new AgentProtocolError("unsupported", "active tab messaging unavailable");
        }
        const tab = await this.activeTabQuery();
        if (!tab || typeof tab.id !== "number" || !tab.url) {
          throw new AgentProtocolError("invalidRequest", "no active HTTPS/localhost tab");
        }
        const parsed = parseStrictPageOrigin(tab.url);
        if (!parsed) {
          throw new AgentProtocolError("unauthorized", "active tab is not a strict HTTPS/localhost page");
        }
        const item = await this.getItemDetail(msg.vault, msg.itemId);
        await this.prepareTab?.(tab.id);
        const isCardOrIdentity = item.kind === "#CreditCard" || item.kind === "#Identity";
        if (isCardOrIdentity) {
          // The popup cannot see which fields the page would receive, so the
          // page shows the same confirmation as an in-page choice would.
          this.cardAndIdentityOffers.set(this.saveKey(tab.id, 0), {
            origin: parsed.origin,
            itemKeys: new Set([this.offerItemKey(item.vault, item.itemId)]),
            expiresAt: this.now() + CARD_AND_IDENTITY_OFFER_TTL_MS
          });
          return await this.activeTabSender(tab.id, {
            kind: "content.offerCardOrIdentityFill",
            expectedOrigin: parsed.origin,
            vault: item.vault,
            itemId: item.itemId,
            itemKind: item.kind
          });
        }
        if (!matchesItemForOrigin(tab.url, item)) {
          throw new AgentProtocolError("unauthorized", "item URL does not match active tab origin");
        }
        const prefs = await this.prefsStore.loadPrefs();
        let totp = null;
        if (prefs.autoCopyTotp && item.kind === "#Login" && (item.fields.totp || item.sections.some((s) => s.fields.some((f) => f.kind === "totp")))) {
          try {
            const tResp = await this.client.call({ op: "getTotp", vault: item.vault, name_or_id: item.itemId });
            if (tResp.status === "totp") totp = tResp;
          } catch {
            totp = null;
          }
        }
        return await this.activeTabSender(tab.id, {
          kind: "content.performFill",
          expectedOrigin: parsed.origin,
          item,
          totp
        });
      }
      case "bg.fillGeneratedInActiveTab": {
        this.requireExtensionPage(sender);
        await this.ensureUnlockedAndPaired();
        if (!msg.value || typeof msg.value !== "string") {
          throw new AgentProtocolError("invalidRequest", "generated secret value is empty");
        }
        if (!this.activeTabQuery || !this.activeTabSender) {
          throw new AgentProtocolError("unsupported", "active tab messaging unavailable");
        }
        const tab = await this.activeTabQuery();
        if (!tab || typeof tab.id !== "number" || !tab.url) {
          throw new AgentProtocolError("invalidRequest", "no active HTTPS/localhost tab");
        }
        const parsed = parseStrictPageOrigin(tab.url);
        if (!parsed) {
          throw new AgentProtocolError("unauthorized", "active tab is not a strict HTTPS/localhost page");
        }
        await this.prepareTab?.(tab.id);
        return await this.activeTabSender(tab.id, {
          kind: "content.fillGeneratedSecret",
          expectedOrigin: parsed.origin,
          value: msg.value
        });
      }
      case "bg.getTabWatchtowerRisks": {
        this.requireExtensionPage(sender);
        await this.ensureUnlockedAndPaired();
        const queriedTab = this.activeTabQuery
          ? await this.activeTabQuery().catch(() => null)
          : null;
        const targetUrl = queriedTab?.url ?? msg.pageUrl;
        const parsed = targetUrl ? parseStrictPageOrigin(targetUrl) : null;
        if (!parsed) {
          return summarizeTabWatchtowerRisks(null, []);
        }
        const hits = await this.searchActiveItems("");
        const matching = hits.filter(
          (hit) =>
            hit.kind === "#Login" &&
            matchesItemForOrigin(parsed.hrefWithoutHash, {
              urls: hit.urls,
              archived: hit.archived,
              trashed: hit.trashed
            })
        );
        const evaluatedInputs: Array<{ summary: ItemSearchResult; detail: ItemDetail | null }> = [];
        for (const summary of matching) {
          let detail: ItemDetail | null = null;
          try {
            detail = await this.getItemDetail(summary.vault, summary.itemId);
          } catch {
            detail = null;
          }
          evaluatedInputs.push({ summary, detail });
        }
        const summaryReport: TabWatchtowerRiskSummary = summarizeTabWatchtowerRisks(
          parsed.origin,
          evaluatedInputs
        );
        return summaryReport;
      }

      // ── Frame-isolated Content Script RPCs (strictly scoped to sender.url) ────
      case "bg.getFrameMatches": {
        const iso = resolveIsolatedFrameOrigin(sender.senderUrl, msg.pageUrl);
        if (!iso.ok) {
          return {
            locked: true,
            pairingRequired: false,
            origin: null,
            idnWarning: null,
            matches: [],
            error: iso.reason
          };
        }
        const st = await this.client.syncStatus();
        if (!st.connected || st.pairingRequired || !st.agentStatus?.unlocked) {
          return {
            locked: true,
            pairingRequired: st.pairingRequired,
            origin: iso.page.origin,
            idnWarning: iso.page.idn.warning,
            matches: []
          };
        }
        const canOfferCardsAndIdentities =
          Boolean(msg.includeCardsAndIdentities) &&
          typeof sender.tabId === "number" &&
          typeof sender.frameId === "number";
        const matches = await this.findMatchingItemsForUrl(
          iso.page.hrefWithoutHash,
          canOfferCardsAndIdentities
        );
        if (typeof sender.tabId === "number" && typeof sender.frameId === "number") {
          const offerKey = this.saveKey(sender.tabId, sender.frameId);
          const offered = matches.filter(
            (match) => match.kind === "#CreditCard" || match.kind === "#Identity"
          );
          if (offered.length > 0) {
            this.cardAndIdentityOffers.set(offerKey, {
              origin: iso.page.origin,
              itemKeys: new Set(offered.map((match) => this.offerItemKey(match.vault, match.itemId))),
              expiresAt: this.now() + CARD_AND_IDENTITY_OFFER_TTL_MS
            });
          } else {
            this.cardAndIdentityOffers.delete(offerKey);
          }
        }
        return {
          locked: false,
          pairingRequired: false,
          origin: iso.page.origin,
          idnWarning: iso.page.idn.warning,
          matches
        };
      }
      case "bg.getItemForFill": {
        const iso = resolveIsolatedFrameOrigin(sender.senderUrl, msg.pageUrl);
        if (!iso.ok) {
          throw new AgentProtocolError("unauthorized", iso.reason);
        }
        await this.ensureUnlockedAndPaired();
        // A missing item and an item bound to another origin fail with the same
        // message, which names neither the item nor its vault, so a frame cannot
        // use the error to test which items exist.
        const detail = await this.getItemDetailForFrame(msg.vault, msg.itemId);
        if (!detail) {
          throw new AgentProtocolError("unauthorized", ITEM_UNAVAILABLE_FOR_ORIGIN);
        }
        if (detail.kind === "#CreditCard" || detail.kind === "#Identity") {
          // Cards and identities are not bound to an origin, so they are only
          // released on the user's approval in the confirmation page.
          if (
            !this.redeemApprovedFill(sender, iso.page.origin, detail.vault, detail.itemId, msg.confirmationToken)
          ) {
            throw new AgentProtocolError("unauthorized", ITEM_UNAVAILABLE_FOR_ORIGIN);
          }
        } else if (!matchesItemForOrigin(iso.page.hrefWithoutHash, detail)) {
          throw new AgentProtocolError("unauthorized", ITEM_UNAVAILABLE_FOR_ORIGIN);
        }
        return detail;
      }
      case "bg.requestCardOrIdentityFill": {
        const iso = resolveIsolatedFrameOrigin(sender.senderUrl, msg.pageUrl);
        if (!iso.ok) {
          throw new AgentProtocolError("unauthorized", iso.reason);
        }
        if (typeof sender.tabId !== "number" || typeof sender.frameId !== "number") {
          throw new AgentProtocolError("unauthorized", ITEM_UNAVAILABLE_FOR_ORIGIN);
        }
        if (!this.wasOfferedCardOrIdentity(sender, iso.page.origin, msg.vault, msg.itemId)) {
          throw new AgentProtocolError("unauthorized", ITEM_UNAVAILABLE_FOR_ORIGIN);
        }
        await this.ensureUnlockedAndPaired();
        const detail = await this.getItemDetailForFrame(msg.vault, msg.itemId);
        if (!detail || (detail.kind !== "#CreditCard" && detail.kind !== "#Identity")) {
          throw new AgentProtocolError("unauthorized", ITEM_UNAVAILABLE_FOR_ORIGIN);
        }
        const fields = Array.isArray(msg.fields)
          ? msg.fields
              .filter((field): field is string => typeof field === "string")
              .slice(0, MAXIMUM_CONFIRMATION_FIELDS)
              .map((field) => field.slice(0, MAXIMUM_CONFIRMATION_FIELD_LENGTH))
          : [];
        // One confirmation per tab at a time.
        for (const [existingToken, existing] of this.fillConfirmations.entries()) {
          if (existing.tabId === sender.tabId) this.fillConfirmations.delete(existingToken);
        }
        const token = this.randomToken();
        this.fillConfirmations.set(token, {
          tabId: sender.tabId,
          frameId: sender.frameId,
          origin: iso.page.origin,
          vault: detail.vault,
          itemId: detail.itemId,
          itemName: detail.name,
          itemKind: detail.kind,
          fields,
          approved: false,
          expiresAt: this.now() + FILL_CONFIRMATION_TTL_MS
        });
        // The confirmation is shown by the top frame, which no embedder can
        // make transparent or cover, whichever frame asked for the fill.
        try {
          await this.sendToFrame(sender.tabId, 0, {
            kind: "content.showFillConfirmation",
            token,
            url: this.confirmationUrl(token)
          });
        } catch (err) {
          this.fillConfirmations.delete(token);
          throw err;
        }
        return { token };
      }
      case "bg.getFillConfirmation": {
        const confirmation = this.confirmationForPage(sender, msg.token);
        return {
          itemName: confirmation.itemName,
          itemKind: confirmation.itemKind,
          origin: confirmation.origin,
          fields: confirmation.fields
        };
      }
      case "bg.answerFillConfirmation": {
        const confirmation = this.confirmationForPage(sender, msg.token);
        const hide = () =>
          this.sendToFrame(confirmation.tabId, 0, { kind: "content.hideFillConfirmation", token: msg.token }).catch(
            () => undefined
          );
        if (msg.approved !== true) {
          this.fillConfirmations.delete(msg.token);
          await hide();
          return { answered: true };
        }
        // The top frame checks that the confirmation it embeds has been
        // visibly presented, unobstructed, for long enough.
        const presented = (await this.sendToFrame(confirmation.tabId, 0, {
          kind: "content.isFillConfirmationPresented",
          token: msg.token
        }).catch(() => null)) as { presented?: boolean } | null;
        if (presented?.presented !== true) {
          throw new AgentProtocolError("actionDenied", "the confirmation was not visible; try again");
        }
        confirmation.approved = true;
        confirmation.expiresAt = this.now() + APPROVED_FILL_TTL_MS;
        await hide();
        await this.sendToFrame(confirmation.tabId, confirmation.frameId, {
          kind: "content.fillConfirmed",
          token: msg.token
        });
        return { answered: true };
      }
      case "bg.getTotpForFill": {
        return await this.getTotpForFrame(msg, sender);
      }
      case "bg.copyTotpForFill": {
        // The frame names the item, not the text, so a page script that
        // reached the content script could not choose what is copied.
        const totp = await this.getTotpForFrame(msg, sender);
        await this.copySecret(totp.code);
        return { copied: true };
      }
      case "bg.stageCredentialSave": {
        const iso = resolveIsolatedFrameOrigin(sender.senderUrl, msg.pageUrl);
        if (!iso.ok || !msg.password) {
          return { staged: false };
        }
        if (typeof sender.tabId !== "number" || typeof sender.frameId !== "number") {
          return { staged: false };
        }
        const key = this.saveKey(sender.tabId, sender.frameId);
        this.pendingSaves.set(key, {
          tabId: sender.tabId,
          frameId: sender.frameId,
          origin: iso.page.origin,
          url: iso.page.hrefWithoutHash,
          username: msg.username.trim(),
          usernameFromUser: msg.usernameFromUser === true,
          password: msg.password,
          expiresAt: this.now() + SAVE_TTL_MS
        });
        return { staged: true };
      }
      case "bg.getPendingSave": {
        const iso = resolveIsolatedFrameOrigin(sender.senderUrl, msg.pageUrl);
        if (!iso.ok || typeof sender.tabId !== "number" || typeof sender.frameId !== "number") {
          return null;
        }
        const entry = this.pendingSaves.get(this.saveKey(sender.tabId, sender.frameId));
        if (!entry || entry.origin !== iso.page.origin) {
          return null;
        }
        const st = this.client.getState();
        if (!st.connected || st.pairingRequired || !st.agentStatus?.unlocked) {
          return null;
        }
        const vaults = await this.listVaultsInternal();
        const writableVaults = vaults.filter((v) => v.role === "owner" || v.role === "writer");
        const candidates = await this.loginsForPage(iso.page.hrefWithoutHash);
        const existing = findMatchingExistingLogin(
          candidates,
          iso.page.origin,
          entry.username,
          entry.usernameFromUser
        );
        const preview: PendingSavePreview = {
          origin: entry.origin,
          url: entry.url,
          username: entry.username,
          existingMatch: existing
            ? {
                vault: existing.vault,
                itemId: existing.itemId,
                name: existing.name,
                hasTotp: Boolean(
                  existing.fields.totp ||
                    existing.sections.some((s) => s.fields.some((f) => f.kind === "totp" && f.value))
                ),
                hasNotes: Boolean(existing.notes && existing.notes.trim().length > 0),
                sectionCount: existing.sections.length
              }
            : null,
          writableVaults
        };
        return preview;
      }
      case "bg.commitPendingSave": {
        const iso = resolveIsolatedFrameOrigin(sender.senderUrl, msg.pageUrl);
        if (!iso.ok || typeof sender.tabId !== "number" || typeof sender.frameId !== "number") {
          throw new AgentProtocolError("unauthorized", "invalid frame for pending save");
        }
        await this.ensureUnlockedAndPaired();
        const key = this.saveKey(sender.tabId, sender.frameId);
        const entry = this.pendingSaves.get(key);
        if (!entry || entry.origin !== iso.page.origin) {
          throw new AgentProtocolError("notFound", "no pending save for this frame");
        }

        const capture = {
          origin: entry.origin,
          url: entry.url,
          username: entry.username,
          password: entry.password
        };
        try {
          if (msg.mode === "update") {
            for (let attempt = 0; ; attempt += 1) {
              const existing = findMatchingExistingLogin(
                await this.loginsForPage(iso.page.hrefWithoutHash),
                iso.page.origin,
                entry.username,
                entry.usernameFromUser
              );
              if (!existing) break;
              try {
                return await this.putItem(existing.vault, buildPutPayloadForSave({ existing, capture }));
              } catch (err) {
                // The agent's copy was older than the item. The refusal
                // brought it up to date, so merge into the item as it is now.
                if (attempt > 0 || !(err instanceof AgentProtocolError && err.code === "conflict")) throw err;
              }
            }
          }
          const vaultRef = await this.resolveWritableVault(msg.targetVault);
          const payload = buildPutPayloadForSave({ existing: null, capture, customName: msg.customName });
          payload.name = unusedItemName(payload.name, await this.itemNames(vaultRef));
          return await this.putItem(vaultRef, payload);
        } finally {
          capture.password = "";
          entry.password = "";
          entry.username = "";
          this.pendingSaves.delete(key);
        }
      }
      case "bg.dismissPendingSave": {
        if (typeof sender.tabId === "number" && typeof sender.frameId === "number") {
          const key = this.saveKey(sender.tabId, sender.frameId);
          const entry = this.pendingSaves.get(key);
          if (entry) {
            entry.password = "";
            entry.username = "";
            this.pendingSaves.delete(key);
          }
        }
        return { dismissed: true };
      }

      // ── WebAuthn Passkeys (strictly bound to sender.url + rpId) ─────────────
      case "bg.lookupPasskeysForRp": {
        const iso = resolveIsolatedFrameOrigin(sender.senderUrl, msg.pageUrl);
        if (!iso.ok) {
          return { locked: true, options: [], reason: iso.reason };
        }
        const rpCheck = validateWebAuthnRpAndOrigin(msg.rpId, iso.page.origin);
        if (!rpCheck.ok) {
          return { locked: false, options: [], reason: rpCheck.reason };
        }
        const st = await this.client.syncStatus();
        if (!st.connected || st.pairingRequired || !st.agentStatus?.unlocked) {
          return { locked: true, pairingRequired: st.pairingRequired, options: [] };
        }
        const hits = await this.searchActiveItems(rpCheck.rpId);
        const allowSet = new Set(msg.allowCredentials ?? []);
        const options: PasskeyOptionSummary[] = [];
        for (const h of hits) {
          if (h.kind !== "#Passkey" && h.kind !== "#Login") continue;
          try {
            const item = await this.getItemDetail(h.vault, h.itemId);
            if (item.kind === "#Passkey") {
              const credId = item.fields.credentialId;
              const itemRp = item.fields.rpId?.toLowerCase();
              if (
                itemRp === rpCheck.rpId &&
                credId &&
                (allowSet.size === 0 || allowSet.has(credId))
              ) {
                options.push({
                  vault: item.vault,
                  itemId: item.itemId,
                  name: item.name,
                  rpId: itemRp,
                  userName: item.fields.userName ?? item.name,
                  credentialIdB64: credId
                });
              }
            } else {
              for (const sec of item.sections) {
                if (sec.title !== "Passkey") continue;
                const getF = (lbl: string) => sec.fields.find((f) => f.label === lbl)?.value;
                const itemRp = getF("rpId")?.toLowerCase();
                const credId = getF("credentialId");
                const userName = getF("userName") ?? item.fields.username ?? item.name;
                if (
                  itemRp === rpCheck.rpId &&
                  credId &&
                  (allowSet.size === 0 || allowSet.has(credId))
                ) {
                  options.push({
                    vault: item.vault,
                    itemId: item.itemId,
                    name: item.name,
                    rpId: itemRp,
                    userName,
                    credentialIdB64: credId
                  });
                }
              }
            }
          } catch {
            // Skip inaccessible item
          }
        }
        return { locked: false, pairingRequired: false, options };
      }
      case "bg.createPasskey": {
        const iso = resolveIsolatedFrameOrigin(sender.senderUrl, msg.pageUrl);
        if (!iso.ok) {
          throw new AgentProtocolError("unauthorized", iso.reason);
        }
        const rpCheck = validateWebAuthnRpAndOrigin(msg.request.rpId, iso.page.origin);
        if (!rpCheck.ok) {
          throw new AgentProtocolError("unauthorized", rpCheck.reason);
        }
        await this.ensureUnlockedAndPaired();
        const vaultRef = await this.resolveWritableVault(msg.vault);
        const resp = await this.client.call({
          op: "createPasskey",
          vault: vaultRef,
          request: {
            ...msg.request,
            rpId: rpCheck.rpId,
            origin: rpCheck.origin
          }
        });
        if (resp.status !== "passkeyCreated") {
          throw new AgentProtocolError("protocol", `unexpected createPasskey response: ${resp.status}`);
        }
        return resp;
      }
      case "bg.getPasskeyAssertion": {
        const iso = resolveIsolatedFrameOrigin(sender.senderUrl, msg.pageUrl);
        if (!iso.ok) {
          throw new AgentProtocolError("unauthorized", iso.reason);
        }
        const rpCheck = validateWebAuthnRpAndOrigin(msg.request.rpId, iso.page.origin);
        if (!rpCheck.ok) {
          throw new AgentProtocolError("unauthorized", rpCheck.reason);
        }
        await this.ensureUnlockedAndPaired();
        const resp = await this.client.call({
          op: "getPasskeyAssertion",
          vault: msg.vault ?? null,
          request: {
            ...msg.request,
            rpId: rpCheck.rpId,
            origin: rpCheck.origin
          }
        });
        if (resp.status !== "passkeyAssertion") {
          throw new AgentProtocolError("protocol", `unexpected getPasskeyAssertion response: ${resp.status}`);
        }
        return resp;
      }
    }
  }
}
