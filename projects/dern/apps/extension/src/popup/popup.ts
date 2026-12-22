import { ALL_SITES_ORIGINS } from "../background/siteAccess.js";
import { getBrowserApi } from "../shared/browserApi.js";
import {
  DEFAULT_API_TOKEN_OPTIONS,
  DEFAULT_PASSPHRASE_OPTIONS,
  DEFAULT_PASSWORD_OPTIONS,
  DEFAULT_PIN_OPTIONS,
  generateSecret,
  type ApiTokenFormat,
  type GeneratorPreset,
  type WordCase
} from "../shared/passwordGen.js";
import type { ExtensionPrefs } from "../shared/prefs.js";
import type {
  BgRequest,
  ItemDetail,
  ItemSearchResult,
  ProfileInfo,
  SessionConnectionState,
  TotpResult,
  VaultSummary
} from "../shared/protocol.js";
import {
  summarizeTabWatchtowerRisks,
  type TabWatchtowerRiskSummary
} from "../shared/watchtower.js";
import {
  buildItemRiskMap,
  derivePopupViewMode,
  formatSasCode,
  formatStrengthSummary,
  formatWatchtowerBannerText,
  partitionTabMatches
} from "./popupState.js";

interface BgEnvelope<T> {
  ok: boolean;
  data?: T;
  error?: string;
}

export interface PopupDeps {
  doc?: Document;
  sendBg?: <T>(req: BgRequest) => Promise<T>;
  getActiveTabUrl?: () => Promise<string | undefined>;
  copyToClipboard?: (text: string) => Promise<void>;
  closePopup?: () => void;
  siteAccess?: PopupSiteAccess;
}

/** The optional all-sites permission, as the Settings toggle sees it. */
export interface PopupSiteAccess {
  granted(): Promise<boolean>;
  /** Must run inside the toggle's click: browsers only ask during a user gesture. */
  request(): Promise<boolean>;
  remove(): Promise<boolean>;
}

interface RawPermissionsApi {
  contains(p: { origins: string[] }): Promise<boolean>;
  request(p: { origins: string[] }): Promise<boolean>;
  remove(p: { origins: string[] }): Promise<boolean>;
}

function browserPopupSiteAccess(): PopupSiteAccess {
  const raw = (globalThis as unknown as { browser?: { permissions?: RawPermissionsApi }; chrome?: { permissions?: RawPermissionsApi } });
  const permissions = raw.browser?.permissions ?? raw.chrome?.permissions;
  const origins = { origins: ALL_SITES_ORIGINS };
  return {
    granted: async () => (permissions ? await permissions.contains(origins) : false),
    request: async () => (permissions ? await permissions.request(origins) : false),
    remove: async () => (permissions ? await permissions.remove(origins) : false)
  };
}

export interface PopupController {
  refresh(): Promise<void>;
  getGeneratedValue(): string;
  destroy(): void;
}

export async function mountPopup(deps: PopupDeps = {}): Promise<PopupController> {
  const doc = deps.doc ?? document;
  const api = deps.sendBg && deps.getActiveTabUrl ? null : getBrowserApi();

  const sendBg =
    deps.sendBg ??
    (async <T>(req: BgRequest): Promise<T> => {
      const res = await api!.runtime.sendMessage<BgEnvelope<T>>(req);
      if (!res || !res.ok) {
        throw new Error(res?.error || "Extension request failed");
      }
      return res.data as T;
    });

  const siteAccess = deps.siteAccess ?? browserPopupSiteAccess();

  const getActiveTabUrl =
    deps.getActiveTabUrl ??
    (async (): Promise<string | undefined> => {
      if (!api?.tabs) return undefined;
      const tabs = await api.tabs.query({ active: true, currentWindow: true });
      return tabs[0]?.url;
    });

  const writeClipboard =
    deps.copyToClipboard ??
    (async (text: string): Promise<void> => {
      await navigator.clipboard.writeText(text);
    });

  const closePopup =
    deps.closePopup ??
    ((): void => {
      if (typeof window !== "undefined" && typeof window.close === "function") {
        window.close();
      }
    });

  function el<T extends HTMLElement>(id: string): T {
    const node = doc.getElementById(id);
    if (!node) throw new Error(`Missing popup element #${id}`);
    return node as T;
  }

  const statusPill = el<HTMLSpanElement>("status-pill");
  const profileSub = el<HTMLDivElement>("profile-sub");
  const lockBtn = el<HTMLButtonElement>("lock-btn");
  const reconnectBtn = el<HTMLButtonElement>("reconnect-btn");
  const errorBanner = el<HTMLDivElement>("error-banner");
  const idnBanner = el<HTMLDivElement>("idn-banner");

  const viewDisconnected = el<HTMLElement>("view-disconnected");
  const viewPairing = el<HTMLElement>("view-pairing");
  const viewLocked = el<HTMLElement>("view-locked");
  const viewUnlocked = el<HTMLElement>("view-unlocked");

  const sasCodeDisplay = el<HTMLDivElement>("sas-code-display");
  const sasMeta = el<HTMLDivElement>("sas-meta");
  const lockReasonText = el<HTMLParagraphElement>("lock-reason-text");
  const passphraseInput = el<HTMLInputElement>("passphrase-input");

  const searchInput = el<HTMLInputElement>("search-input");
  const watchtowerBanner = el<HTMLDivElement>("watchtower-banner");
  const tabOriginLabel = el<HTMLDivElement>("tab-origin-label");
  const itemsList = el<HTMLDivElement>("items-list");

  const totpDrawer = el<HTMLDivElement>("totp-drawer");
  const totpItemName = el<HTMLSpanElement>("totp-item-name");
  const totpCodeVal = el<HTMLSpanElement>("totp-code-val");
  const totpBarFill = el<HTMLDivElement>("totp-bar-fill");
  const totpRemaining = el<HTMLDivElement>("totp-remaining");

  let currentState: SessionConnectionState | null = null;
  let currentActiveTabUrl: string | undefined;
  let allItems: ItemSearchResult[] = [];
  let tabRiskSummary: TabWatchtowerRiskSummary | null = null;
  let activeTotpTarget: { vault: string; itemId: string; name: string } | null = null;
  let activeTotp: TotpResult | null = null;
  let totpTimer: ReturnType<typeof setInterval> | null = null;
  let pairingPollTimer: ReturnType<typeof setInterval> | null = null;
  let genPreset: GeneratorPreset = "password";
  let currentGenerated = "";

  function showError(msg: string | null): void {
    if (!msg) {
      errorBanner.classList.add("hidden");
      errorBanner.textContent = "";
    } else {
      errorBanner.textContent = msg;
      errorBanner.classList.remove("hidden");
    }
  }

  /** Copies a secret through the agent, which wipes it; see `bg.copySecret`. */
  async function copySecret(text: string, label: string): Promise<void> {
    try {
      await sendBg({ kind: "bg.copySecret", text });
      showCopied(label);
    } catch (err) {
      showError(err instanceof Error ? err.message : String(err));
    }
  }

  async function copyText(text: string, label: string): Promise<void> {
    await writeClipboard(text);
    showCopied(label);
  }

  function showCopied(label: string): void {
    profileSub.textContent = `Copied ${label}`;
    setTimeout(() => {
      if (currentState?.agentStatus?.activeLabel) {
        profileSub.textContent = currentState.agentStatus.activeLabel;
      }
    }, 1500);
  }

  function stopPairingPoll(): void {
    if (pairingPollTimer) {
      clearInterval(pairingPollTimer);
      pairingPollTimer = null;
    }
  }

  function startPairingPoll(): void {
    if (pairingPollTimer) return;
    pairingPollTimer = setInterval(() => {
      void sendBg<SessionConnectionState>({ kind: "bg.checkPairing" })
        .then(renderState)
        .catch(() => undefined);
    }, 2000);
  }

  function stopTotpTimer(): void {
    if (totpTimer) {
      clearInterval(totpTimer);
      totpTimer = null;
    }
  }

  async function refreshActiveTotp(): Promise<void> {
    if (!activeTotpTarget) return;
    try {
      const res = await sendBg<TotpResult>({
        kind: "bg.getTotp",
        vault: activeTotpTarget.vault,
        nameOrId: activeTotpTarget.itemId
      });
      activeTotp = res;
      renderTotpDrawer();
    } catch (err) {
      showError(err instanceof Error ? err.message : String(err));
    }
  }

  function renderTotpDrawer(): void {
    if (!activeTotpTarget || !activeTotp) {
      totpDrawer.classList.add("hidden");
      stopTotpTimer();
      return;
    }
    totpDrawer.classList.remove("hidden");
    totpItemName.textContent = activeTotpTarget.name;
    const c = activeTotp.code;
    totpCodeVal.textContent = c.length === 6 ? `${c.slice(0, 3)} ${c.slice(3)}` : c;
    const pct = Math.max(0, Math.min(100, (activeTotp.remaining / activeTotp.period) * 100));
    totpBarFill.style.width = `${pct}%`;
    totpRemaining.textContent = `Refreshes in ${activeTotp.remaining}s`;
  }

  function openTotpViewer(vault: string, itemId: string, name: string): void {
    activeTotpTarget = { vault, itemId, name };
    void refreshActiveTotp();
    stopTotpTimer();
    totpTimer = setInterval(() => {
      if (!activeTotp) return;
      if (activeTotp.remaining <= 1) {
        void refreshActiveTotp();
      } else {
        activeTotp = { ...activeTotp, remaining: activeTotp.remaining - 1 };
        renderTotpDrawer();
      }
    }, 1000);
  }

  function renderItems(): void {
    const query = searchInput.value.trim().toLowerCase();
    const filtered = query
      ? allItems.filter(
          (i) =>
            i.name.toLowerCase().includes(query) ||
            i.kind.toLowerCase().includes(query) ||
            i.urls.some((u) => u.toLowerCase().includes(query))
        )
      : allItems;

    const { tabOrigin, idnWarning, matching, others } = partitionTabMatches(
      filtered,
      currentActiveTabUrl
    );

    if (idnWarning) {
      idnBanner.textContent = idnWarning;
      idnBanner.classList.remove("hidden");
    } else {
      idnBanner.classList.add("hidden");
    }

    const activeTabMatchAll = partitionTabMatches(allItems, currentActiveTabUrl);
    const effectiveSummary =
      tabRiskSummary ??
      summarizeTabWatchtowerRisks(
        activeTabMatchAll.tabOrigin,
        activeTabMatchAll.matching.map((summary) => ({ summary, detail: null }))
      );
    const bannerText = formatWatchtowerBannerText(effectiveSummary);
    if (bannerText) {
      watchtowerBanner.textContent = bannerText;
      watchtowerBanner.classList.remove("hidden");
    } else {
      watchtowerBanner.textContent = "";
      watchtowerBanner.classList.add("hidden");
    }

    const riskMap = buildItemRiskMap(effectiveSummary, allItems);

    tabOriginLabel.textContent = tabOrigin
      ? `Active tab: ${tabOrigin} (${matching.length} matching)`
      : "Active tab is not an HTTPS / localhost login target";

    itemsList.replaceChildren();
    const ordered = [...matching, ...others];
    if (ordered.length === 0) {
      const empty = doc.createElement("div");
      empty.className = "muted small";
      empty.textContent = "No matching items in unlocked vaults.";
      itemsList.appendChild(empty);
      return;
    }

    const matchingIds = new Set(matching.map((m) => `${m.vault}:${m.itemId}`));

    for (const item of ordered) {
      const card = doc.createElement("div");
      card.className = "item-card";
      card.setAttribute("data-item-id", item.itemId);

      const row = doc.createElement("div");
      row.className = "item-row";
      const left = doc.createElement("div");
      const nameEl = doc.createElement("div");
      nameEl.className = "item-name";
      nameEl.textContent = item.name;
      const kindEl = doc.createElement("div");
      kindEl.className = "item-kind";
      const key = `${item.vault}:${item.itemId}`;
      const isMatch = matchingIds.has(key);
      kindEl.textContent = `${item.kind.replace("#", "")}${isMatch ? " • Site match" : ""}${
        item.hasTotp ? " • TOTP" : ""
      }`;
      left.append(nameEl, kindEl);
      row.appendChild(left);
      card.appendChild(row);

      const itemRisk = riskMap.get(key);
      if (itemRisk && itemRisk.labels.length > 0) {
        const risksRow = doc.createElement("div");
        risksRow.className = "item-risks";
        for (const lbl of itemRisk.labels) {
          const pill = doc.createElement("span");
          const isHighPill =
            itemRisk.highestSeverity === "high" &&
            (lbl.startsWith("Weak") || lbl.startsWith("Insecure") || lbl.startsWith("Rotate"));
          pill.className = `risk-pill ${isHighPill ? "risk-high" : "risk-medium"}`;
          pill.textContent = lbl;
          risksRow.appendChild(pill);
        }
        card.appendChild(risksRow);
      }

      const actions = doc.createElement("div");
      actions.className = "item-actions";

      if (
        tabOrigin &&
        (isMatch || item.kind === "#CreditCard" || item.kind === "#Identity")
      ) {
        const fillBtn = doc.createElement("button");
        fillBtn.type = "button";
        fillBtn.className = "btn btn-xs btn-primary";
        fillBtn.textContent = "Fill";
        fillBtn.addEventListener("click", () => {
          void sendBg({
            kind: "bg.triggerActiveTabFill",
            vault: item.vault,
            itemId: item.itemId
          })
            .then(() => closePopup())
            .catch((err) => showError(err instanceof Error ? err.message : String(err)));
        });
        actions.appendChild(fillBtn);
      }

      if (item.kind === "#Login") {
        const copyUserBtn = doc.createElement("button");
        copyUserBtn.type = "button";
        copyUserBtn.className = "btn btn-xs";
        copyUserBtn.textContent = "User";
        copyUserBtn.addEventListener("click", () => {
          void sendBg<ItemDetail>({
            kind: "bg.getItem",
            vault: item.vault,
            nameOrId: item.itemId
          })
            .then((d) => copyText(d.fields.username ?? d.fields.email ?? "", "username"))
            .catch((err) => showError(err instanceof Error ? err.message : String(err)));
        });
        actions.appendChild(copyUserBtn);

        const copyPwBtn = doc.createElement("button");
        copyPwBtn.type = "button";
        copyPwBtn.className = "btn btn-xs";
        copyPwBtn.textContent = "Pass";
        copyPwBtn.addEventListener("click", () => {
          void sendBg<ItemDetail>({
            kind: "bg.getItem",
            vault: item.vault,
            nameOrId: item.itemId
          })
            .then((d) => copySecret(d.fields.password ?? "", "password"))
            .catch((err) => showError(err instanceof Error ? err.message : String(err)));
        });
        actions.appendChild(copyPwBtn);
      }

      if (item.hasTotp) {
        const totpBtn = doc.createElement("button");
        totpBtn.type = "button";
        totpBtn.className = "btn btn-xs";
        totpBtn.textContent = "TOTP";
        totpBtn.addEventListener("click", () => {
          openTotpViewer(item.vault, item.itemId, item.name);
        });
        actions.appendChild(totpBtn);
      }

      card.appendChild(actions);
      itemsList.appendChild(card);
    }
  }

  async function loadUnlockedWorkspace(): Promise<void> {
    const [items, vaults, profilesResp, prefs, risks] = await Promise.all([
      sendBg<ItemSearchResult[]>({ kind: "bg.searchItems", query: "" }),
      sendBg<VaultSummary[]>({ kind: "bg.listVaults" }),
      sendBg<{ profiles: ProfileInfo[]; active_did: string | null }>({ kind: "bg.listProfiles" }),
      sendBg<ExtensionPrefs>({ kind: "bg.getPrefs" }),
      sendBg<TabWatchtowerRiskSummary>({
        kind: "bg.getTabWatchtowerRisks",
        pageUrl: currentActiveTabUrl
      }).catch(() => null)
    ]);
    allItems = items;
    tabRiskSummary = risks;
    renderItems();

    const vaultSelect = el<HTMLSelectElement>("pref-default-vault");
    vaultSelect.replaceChildren();
    const autoOpt = doc.createElement("option");
    autoOpt.value = "";
    autoOpt.textContent = "Auto (first writable vault)";
    vaultSelect.appendChild(autoOpt);
    for (const v of vaults.filter((x) => x.role === "owner" || x.role === "writer")) {
      const opt = doc.createElement("option");
      opt.value = v.vault;
      opt.textContent = v.name;
      if (prefs.defaultVault === v.vault) opt.selected = true;
      vaultSelect.appendChild(opt);
    }

    const profileSelect = el<HTMLSelectElement>("profile-select");
    profileSelect.replaceChildren();
    for (const p of profilesResp.profiles) {
      const opt = doc.createElement("option");
      opt.value = p.did;
      opt.textContent = `${p.label} (${p.did.slice(0, 18)}...)`;
      if (p.did === profilesResp.active_did || p.active) opt.selected = true;
      profileSelect.appendChild(opt);
    }

    el<HTMLInputElement>("pref-autocopy-totp").checked = prefs.autoCopyTotp;
    el<HTMLInputElement>("pref-inline-icons").checked = prefs.showInlineIcons;
    el<HTMLInputElement>("pref-all-sites").checked = await siteAccess.granted().catch(() => false);

    const meta = el<HTMLDivElement>("settings-session-meta");
    meta.textContent = `Origin: ${currentState?.origin ?? "?"} • Session: ${
      currentState?.sessionId?.slice(0, 12) ?? "none"
    }...`;
  }

  function renderState(state: SessionConnectionState): void {
    currentState = state;
    const mode = derivePopupViewMode(state);

    viewDisconnected.classList.toggle("hidden", mode !== "disconnected");
    viewPairing.classList.toggle("hidden", mode !== "pairing");
    viewLocked.classList.toggle("hidden", mode !== "locked");
    viewUnlocked.classList.toggle("hidden", mode !== "unlocked");

    lockBtn.classList.toggle("hidden", mode !== "unlocked");
    reconnectBtn.classList.toggle("hidden", mode !== "disconnected");

    if (mode === "disconnected") {
      stopPairingPoll();
      stopTotpTimer();
      statusPill.textContent = "Offline";
      statusPill.className = "pill pill-muted";
      profileSub.textContent = "Disconnected";
      if (state.lastError) showError(state.lastError);
      return;
    }

    showError(null);
    if (mode === "pairing") {
      statusPill.textContent = "Pair";
      statusPill.className = "pill pill-warn";
      profileSub.textContent = "Awaiting SAS approval";
      sasCodeDisplay.textContent = formatSasCode(state.sasCode);
      sasMeta.textContent = `Origin: ${state.origin ?? ""} • Session: ${state.sessionId ?? ""}`;
      startPairingPoll();
      return;
    }

    stopPairingPoll();

    if (mode === "locked") {
      stopTotpTimer();
      statusPill.textContent = "Locked";
      statusPill.className = "pill pill-warn";
      profileSub.textContent = "Locked";
      lockReasonText.textContent = state.agentStatus?.lastLockReason
        ? `Locked (${state.agentStatus.lastLockReason}). Unlock in Dern Desktop or below.`
        : "Unlock Dern in the Desktop App or authenticate below.";
      return;
    }

    statusPill.textContent = "Unlocked";
    statusPill.className = "pill pill-ok";
    const label = state.agentStatus?.activeLabel || "Unlocked";
    const ttl = state.agentStatus?.idleRemainingSecs;
    profileSub.textContent = typeof ttl === "number" ? `${label} • ${Math.ceil(ttl / 60)}m` : label;

    void loadUnlockedWorkspace().catch((err) =>
      showError(err instanceof Error ? err.message : String(err))
    );
  }

  function syncPresetUi(): void {
    for (const btn of Array.from(doc.querySelectorAll<HTMLButtonElement>("[data-preset]"))) {
      const active = btn.dataset.preset === genPreset;
      btn.classList.toggle("btn-primary", active);
    }
    el<HTMLDivElement>("gen-password-opts").classList.toggle("hidden", genPreset !== "password");
    el<HTMLDivElement>("gen-passphrase-opts").classList.toggle("hidden", genPreset !== "passphrase");
    el<HTMLDivElement>("gen-pin-opts").classList.toggle("hidden", genPreset !== "pin");
    el<HTMLDivElement>("gen-token-opts").classList.toggle("hidden", genPreset !== "apiToken");
  }

  function updateGeneratorOutput(): void {
    syncPresetUi();
    const entropyEl = el<HTMLSpanElement>("gen-entropy");
    const strengthFillEl = el<HTMLDivElement>("gen-strength-fill");
    const outEl = el<HTMLDivElement>("gen-output");

    let generated;
    if (genPreset === "password") {
      const len = Number.parseInt(el<HTMLInputElement>("gen-len-range").value, 10) || 20;
      el<HTMLElement>("gen-len-val").textContent = String(len);
      generated = generateSecret({
        kind: "password",
        options: {
          ...DEFAULT_PASSWORD_OPTIONS,
          length: len,
          uppercase: el<HTMLInputElement>("gen-upper").checked,
          lowercase: el<HTMLInputElement>("gen-lower").checked,
          digits: el<HTMLInputElement>("gen-digits").checked,
          symbols: el<HTMLInputElement>("gen-symbols").checked,
          excludeAmbiguous: el<HTMLInputElement>("gen-ambiguous").checked
        }
      });
    } else if (genPreset === "passphrase") {
      const words = Number.parseInt(el<HTMLInputElement>("gen-words-range").value, 10) || 6;
      el<HTMLElement>("gen-words-val").textContent = String(words);
      generated = generateSecret({
        kind: "passphrase",
        options: {
          ...DEFAULT_PASSPHRASE_OPTIONS,
          words,
          separator: el<HTMLSelectElement>("gen-phrase-sep").value || "-",
          case: (el<HTMLSelectElement>("gen-phrase-case").value as WordCase) || "lower",
          includeNumber: el<HTMLInputElement>("gen-phrase-number").checked,
          includeSymbol: el<HTMLInputElement>("gen-phrase-symbol").checked
        }
      });
    } else if (genPreset === "pin") {
      const length = Number.parseInt(el<HTMLInputElement>("gen-pin-range").value, 10) || 6;
      el<HTMLElement>("gen-pin-val").textContent = String(length);
      generated = generateSecret({
        kind: "pin",
        options: {
          ...DEFAULT_PIN_OPTIONS,
          length,
          avoidTrivial: el<HTMLInputElement>("gen-pin-trivial").checked
        }
      });
    } else {
      const format = (el<HTMLSelectElement>("gen-token-format").value as ApiTokenFormat) || "base64Url";
      const byteLen = Number.parseInt(el<HTMLInputElement>("gen-token-bytes-range").value, 10) || 32;
      el<HTMLElement>("gen-token-bytes-val").textContent = String(byteLen);
      el<HTMLElement>("gen-token-bytes-row").classList.toggle("hidden", format === "uuidV4");
      const rawPrefix = el<HTMLInputElement>("gen-token-prefix").value.replace(/\s+/g, "").slice(0, 32);
      generated = generateSecret({
        kind: "apiToken",
        options: {
          ...DEFAULT_API_TOKEN_OPTIONS,
          format,
          byteLen,
          prefix: rawPrefix.length > 0 ? rawPrefix : null
        }
      });
    }

    currentGenerated = generated.value;
    outEl.textContent = currentGenerated;
    const meter = formatStrengthSummary(generated.strength);
    entropyEl.textContent = meter.label;
    entropyEl.className = meter.badgeClass;
    strengthFillEl.style.width = `${meter.fillPercent}%`;
  }

  function wireEvents(): void {
    el<HTMLButtonElement>("retry-connect-btn").addEventListener("click", () => {
      void sendBg<SessionConnectionState>({ kind: "bg.reconnect" })
        .then(renderState)
        .catch((err) => showError(err instanceof Error ? err.message : String(err)));
    });
    reconnectBtn.addEventListener("click", () => {
      void sendBg<SessionConnectionState>({ kind: "bg.reconnect" })
        .then(renderState)
        .catch((err) => showError(err instanceof Error ? err.message : String(err)));
    });

    el<HTMLButtonElement>("check-pairing-btn").addEventListener("click", () => {
      void sendBg<SessionConnectionState>({ kind: "bg.checkPairing" })
        .then(renderState)
        .catch((err) => showError(err instanceof Error ? err.message : String(err)));
    });

    el<HTMLButtonElement>("unlock-protector-btn").addEventListener("click", () => {
      void sendBg<SessionConnectionState>({ kind: "bg.unlockWithProtector" })
        .then(renderState)
        .catch((err) => showError(err instanceof Error ? err.message : String(err)));
    });

    el<HTMLFormElement>("unlock-passphrase-form").addEventListener("submit", (e) => {
      e.preventDefault();
      const passphrase = passphraseInput.value;
      passphraseInput.value = "";
      if (!passphrase) return;
      void sendBg<SessionConnectionState>({ kind: "bg.unlockWithPassphrase", passphrase })
        .then(renderState)
        .catch((err) => showError(err instanceof Error ? err.message : String(err)));
    });

    lockBtn.addEventListener("click", () => {
      void sendBg<SessionConnectionState>({ kind: "bg.lock" })
        .then(renderState)
        .catch((err) => showError(err instanceof Error ? err.message : String(err)));
    });

    searchInput.addEventListener("input", () => renderItems());

    el<HTMLButtonElement>("totp-close-btn").addEventListener("click", () => {
      activeTotpTarget = null;
      activeTotp = null;
      renderTotpDrawer();
    });
    el<HTMLButtonElement>("totp-copy-btn").addEventListener("click", () => {
      if (activeTotp?.code) {
        void copySecret(activeTotp.code, "TOTP code");
      }
    });

    for (const btn of Array.from(doc.querySelectorAll<HTMLButtonElement>(".tab"))) {
      btn.addEventListener("click", () => {
        const tab = btn.dataset.tab;
        for (const t of Array.from(doc.querySelectorAll<HTMLButtonElement>(".tab"))) {
          t.classList.toggle("active", t === btn);
        }
        el<HTMLElement>("panel-vault").classList.toggle("hidden", tab !== "vault");
        el<HTMLElement>("panel-gen").classList.toggle("hidden", tab !== "gen");
        el<HTMLElement>("panel-settings").classList.toggle("hidden", tab !== "settings");
      });
    }

    for (const btn of Array.from(doc.querySelectorAll<HTMLButtonElement>("[data-preset]"))) {
      btn.addEventListener("click", () => {
        genPreset = (btn.dataset.preset as GeneratorPreset) || "password";
        updateGeneratorOutput();
      });
    }

    el<HTMLButtonElement>("gen-regen-btn").addEventListener("click", updateGeneratorOutput);
    el<HTMLButtonElement>("gen-copy-btn").addEventListener("click", () => {
      void copySecret(currentGenerated, "generated secret");
    });
    el<HTMLButtonElement>("gen-fill-btn").addEventListener("click", () => {
      if (!currentGenerated) return;
      showError(null);
      void sendBg<{ filledCount?: number }>({
        kind: "bg.fillGeneratedInActiveTab",
        value: currentGenerated
      })
        .then((res) => {
          if (res && typeof res.filledCount === "number" && res.filledCount === 0) {
            showError("No visible password field found on the active tab.");
            return;
          }
          closePopup();
        })
        .catch((err) => showError(err instanceof Error ? err.message : String(err)));
    });

    const passwordClassIds = ["gen-upper", "gen-lower", "gen-digits", "gen-symbols"] as const;
    for (const id of passwordClassIds) {
      el<HTMLInputElement>(id).addEventListener("change", () => {
        const checkedCount = passwordClassIds.filter(
          (cid) => el<HTMLInputElement>(cid).checked
        ).length;
        if (checkedCount === 0) {
          el<HTMLInputElement>(id).checked = true;
          return;
        }
        updateGeneratorOutput();
      });
    }

    for (const id of [
      "gen-len-range",
      "gen-ambiguous",
      "gen-words-range",
      "gen-phrase-sep",
      "gen-phrase-case",
      "gen-phrase-number",
      "gen-phrase-symbol",
      "gen-pin-range",
      "gen-pin-trivial",
      "gen-token-format",
      "gen-token-bytes-range",
      "gen-token-prefix"
    ]) {
      const node = el<HTMLElement>(id);
      node.addEventListener("input", updateGeneratorOutput);
      node.addEventListener("change", updateGeneratorOutput);
    }

    el<HTMLInputElement>("pref-autocopy-totp").addEventListener("change", (e) => {
      const checked = (e.target as HTMLInputElement).checked;
      void sendBg({ kind: "bg.setPrefs", prefs: { autoCopyTotp: checked } });
    });
    el<HTMLInputElement>("pref-inline-icons").addEventListener("change", (e) => {
      const checked = (e.target as HTMLInputElement).checked;
      void sendBg({ kind: "bg.setPrefs", prefs: { showInlineIcons: checked } });
    });
    el<HTMLInputElement>("pref-all-sites").addEventListener("change", (e) => {
      const toggle = e.target as HTMLInputElement;
      const wanted = toggle.checked;
      const change = wanted ? siteAccess.request() : siteAccess.remove();
      void change
        .then(async () => {
          toggle.checked = await siteAccess.granted();
        })
        .catch(() => {
          toggle.checked = !wanted;
        });
    });
    el<HTMLSelectElement>("pref-default-vault").addEventListener("change", (e) => {
      const val = (e.target as HTMLSelectElement).value || null;
      void sendBg({ kind: "bg.setPrefs", prefs: { defaultVault: val } });
    });
    el<HTMLSelectElement>("profile-select").addEventListener("change", (e) => {
      const did = (e.target as HTMLSelectElement).value;
      if (!did) return;
      void sendBg<SessionConnectionState>({ kind: "bg.switchProfile", did })
        .then(renderState)
        .catch((err) => showError(err instanceof Error ? err.message : String(err)));
    });
  }

  async function refresh(): Promise<void> {
    try {
      currentActiveTabUrl = await getActiveTabUrl();
    } catch {
      currentActiveTabUrl = undefined;
    }

    try {
      const state = await sendBg<SessionConnectionState>({ kind: "bg.getState" });
      renderState(state);
    } catch (err) {
      renderState({
        connected: false,
        paired: false,
        pairingRequired: false,
        sessionId: null,
        sasCode: null,
        origin: null,
        lastError: err instanceof Error ? err.message : String(err),
        agentStatus: null
      });
    }
  }

  wireEvents();
  updateGeneratorOutput();
  await refresh();

  return {
    refresh,
    getGeneratedValue: () => currentGenerated,
    destroy: () => {
      stopPairingPoll();
      stopTotpTimer();
    }
  };
}

const g = globalThis as unknown as {
  browser?: unknown;
  chrome?: unknown;
};

if (
  typeof document !== "undefined" &&
  document.getElementById("app") !== null &&
  (g.browser !== undefined || g.chrome !== undefined)
) {
  void mountPopup();
}
