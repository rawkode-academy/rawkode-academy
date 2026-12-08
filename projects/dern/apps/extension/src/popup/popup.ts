import { getBrowserApi } from "../shared/browserApi.js";
import {
  DEFAULT_PASSWORD_OPTIONS,
  estimatePasswordEntropyBits,
  generatePassphrase,
  generatePassword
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
import { derivePopupViewMode, formatSasCode, partitionTabMatches } from "./popupState.js";

interface BgEnvelope<T> {
  ok: boolean;
  data?: T;
  error?: string;
}

const api = getBrowserApi();

async function sendBg<T>(req: BgRequest): Promise<T> {
  const res = await api.runtime.sendMessage<BgEnvelope<T>>(req);
  if (!res || !res.ok) {
    throw new Error(res?.error || "Extension request failed");
  }
  return res.data as T;
}

function el<T extends HTMLElement>(id: string): T {
  const node = document.getElementById(id);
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
let activeTotpTarget: { vault: string; itemId: string; name: string } | null = null;
let activeTotp: TotpResult | null = null;
let totpTimer: ReturnType<typeof setInterval> | null = null;
let pairingPollTimer: ReturnType<typeof setInterval> | null = null;
let genMode: "chars" | "words" = "chars";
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

async function copyText(text: string, label: string): Promise<void> {
  await navigator.clipboard.writeText(text);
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

  tabOriginLabel.textContent = tabOrigin
    ? `Active tab: ${tabOrigin} (${matching.length} matching)`
    : "Active tab is not an HTTPS / localhost login target";

  itemsList.replaceChildren();
  const ordered = [...matching, ...others];
  if (ordered.length === 0) {
    const empty = document.createElement("div");
    empty.className = "muted small";
    empty.textContent = "No matching items in unlocked vaults.";
    itemsList.appendChild(empty);
    return;
  }

  const matchingIds = new Set(matching.map((m) => `${m.vault}:${m.itemId}`));

  for (const item of ordered) {
    const card = document.createElement("div");
    card.className = "item-card";

    const row = document.createElement("div");
    row.className = "item-row";
    const left = document.createElement("div");
    const nameEl = document.createElement("div");
    nameEl.className = "item-name";
    nameEl.textContent = item.name;
    const kindEl = document.createElement("div");
    kindEl.className = "item-kind";
    const isMatch = matchingIds.has(`${item.vault}:${item.itemId}`);
    kindEl.textContent = `${item.kind.replace("#", "")}${isMatch ? " • Site match" : ""}${
      item.hasTotp ? " • TOTP" : ""
    }`;
    left.append(nameEl, kindEl);
    row.appendChild(left);
    card.appendChild(row);

    const actions = document.createElement("div");
    actions.className = "item-actions";

    if (
      tabOrigin &&
      (isMatch || item.kind === "#CreditCard" || item.kind === "#Identity")
    ) {
      const fillBtn = document.createElement("button");
      fillBtn.type = "button";
      fillBtn.className = "btn btn-xs btn-primary";
      fillBtn.textContent = "Fill";
      fillBtn.addEventListener("click", () => {
        void sendBg({
          kind: "bg.triggerActiveTabFill",
          vault: item.vault,
          itemId: item.itemId
        })
          .then(() => window.close())
          .catch((err) => showError(err instanceof Error ? err.message : String(err)));
      });
      actions.appendChild(fillBtn);
    }

    if (item.kind === "#Login") {
      const copyUserBtn = document.createElement("button");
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

      const copyPwBtn = document.createElement("button");
      copyPwBtn.type = "button";
      copyPwBtn.className = "btn btn-xs";
      copyPwBtn.textContent = "Pass";
      copyPwBtn.addEventListener("click", () => {
        void sendBg<ItemDetail>({
          kind: "bg.getItem",
          vault: item.vault,
          nameOrId: item.itemId
        })
          .then((d) => copyText(d.fields.password ?? "", "password"))
          .catch((err) => showError(err instanceof Error ? err.message : String(err)));
      });
      actions.appendChild(copyPwBtn);
    }

    if (item.hasTotp) {
      const totpBtn = document.createElement("button");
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
  const [items, vaults, profilesResp, prefs] = await Promise.all([
    sendBg<ItemSearchResult[]>({ kind: "bg.searchItems", query: "" }),
    sendBg<VaultSummary[]>({ kind: "bg.listVaults" }),
    sendBg<{ profiles: ProfileInfo[]; active_did: string | null }>({ kind: "bg.listProfiles" }),
    sendBg<ExtensionPrefs>({ kind: "bg.getPrefs" })
  ]);
  allItems = items;
  renderItems();

  const vaultSelect = el<HTMLSelectElement>("pref-default-vault");
  vaultSelect.replaceChildren();
  const autoOpt = document.createElement("option");
  autoOpt.value = "";
  autoOpt.textContent = "Auto (first writable vault)";
  vaultSelect.appendChild(autoOpt);
  for (const v of vaults.filter((x) => x.role === "owner" || x.role === "writer")) {
    const opt = document.createElement("option");
    opt.value = v.vault;
    opt.textContent = v.name;
    if (prefs.defaultVault === v.vault) opt.selected = true;
    vaultSelect.appendChild(opt);
  }

  const profileSelect = el<HTMLSelectElement>("profile-select");
  profileSelect.replaceChildren();
  for (const p of profilesResp.profiles) {
    const opt = document.createElement("option");
    opt.value = p.did;
    opt.textContent = `${p.label} (${p.did.slice(0, 18)}...)`;
    if (p.did === profilesResp.active_did || p.active) opt.selected = true;
    profileSelect.appendChild(opt);
  }

  el<HTMLInputElement>("pref-autocopy-totp").checked = prefs.autoCopyTotp;
  el<HTMLInputElement>("pref-inline-icons").checked = prefs.showInlineIcons;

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

function updateGeneratorOutput(): void {
  const optsWrap = el<HTMLDivElement>("gen-char-opts");
  const entropyEl = el<HTMLSpanElement>("gen-entropy");
  const outEl = el<HTMLDivElement>("gen-output");
  if (genMode === "words") {
    optsWrap.classList.add("hidden");
    currentGenerated = generatePassphrase(5);
    entropyEl.textContent = "~37 bits (5 words)";
  } else {
    optsWrap.classList.remove("hidden");
    const len = Number.parseInt(el<HTMLInputElement>("gen-len-range").value, 10) || 20;
    el<HTMLElement>("gen-len-val").textContent = String(len);
    const opts = {
      ...DEFAULT_PASSWORD_OPTIONS,
      length: len,
      uppercase: el<HTMLInputElement>("gen-upper").checked,
      lowercase: el<HTMLInputElement>("gen-lower").checked,
      digits: el<HTMLInputElement>("gen-digits").checked,
      symbols: el<HTMLInputElement>("gen-symbols").checked,
      avoidAmbiguous: el<HTMLInputElement>("gen-ambiguous").checked
    };
    currentGenerated = generatePassword(opts);
    entropyEl.textContent = `~${estimatePasswordEntropyBits(opts)} bits`;
  }
  outEl.textContent = currentGenerated;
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
      void copyText(activeTotp.code, "TOTP code");
    }
  });

  for (const btn of Array.from(document.querySelectorAll<HTMLButtonElement>(".tab"))) {
    btn.addEventListener("click", () => {
      const tab = btn.dataset.tab;
      for (const t of Array.from(document.querySelectorAll<HTMLButtonElement>(".tab"))) {
        t.classList.toggle("active", t === btn);
      }
      el<HTMLElement>("panel-vault").classList.toggle("hidden", tab !== "vault");
      el<HTMLElement>("panel-gen").classList.toggle("hidden", tab !== "gen");
      el<HTMLElement>("panel-settings").classList.toggle("hidden", tab !== "settings");
    });
  }

  el<HTMLButtonElement>("gen-mode-chars").addEventListener("click", () => {
    genMode = "chars";
    el<HTMLButtonElement>("gen-mode-chars").classList.add("btn-primary");
    el<HTMLButtonElement>("gen-mode-words").classList.remove("btn-primary");
    updateGeneratorOutput();
  });
  el<HTMLButtonElement>("gen-mode-words").addEventListener("click", () => {
    genMode = "words";
    el<HTMLButtonElement>("gen-mode-words").classList.add("btn-primary");
    el<HTMLButtonElement>("gen-mode-chars").classList.remove("btn-primary");
    updateGeneratorOutput();
  });
  el<HTMLButtonElement>("gen-regen-btn").addEventListener("click", updateGeneratorOutput);
  el<HTMLButtonElement>("gen-copy-btn").addEventListener("click", () => {
    void copyText(currentGenerated, "generated password");
  });
  for (const id of [
    "gen-len-range",
    "gen-upper",
    "gen-lower",
    "gen-digits",
    "gen-symbols",
    "gen-ambiguous"
  ]) {
    el<HTMLInputElement>(id).addEventListener("input", updateGeneratorOutput);
  }

  el<HTMLInputElement>("pref-autocopy-totp").addEventListener("change", (e) => {
    const checked = (e.target as HTMLInputElement).checked;
    void sendBg({ kind: "bg.setPrefs", prefs: { autoCopyTotp: checked } });
  });
  el<HTMLInputElement>("pref-inline-icons").addEventListener("change", (e) => {
    const checked = (e.target as HTMLInputElement).checked;
    void sendBg({ kind: "bg.setPrefs", prefs: { showInlineIcons: checked } });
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

async function initPopup(): Promise<void> {
  wireEvents();
  updateGeneratorOutput();

  try {
    if (api.tabs) {
      const tabs = await api.tabs.query({ active: true, currentWindow: true });
      currentActiveTabUrl = tabs[0]?.url;
    }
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

void initPopup();
