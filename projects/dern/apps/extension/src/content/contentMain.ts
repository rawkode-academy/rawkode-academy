import { getBrowserApi } from "../shared/browserApi.js";
import type {
  BgRequest,
  ItemDetail,
  PasskeyAssertionResult,
  PasskeyCreatedResult,
  PasskeyOptionSummary,
  PendingSavePreview,
  TotpResult
} from "../shared/protocol.js";
import { AutofillController, type AutofillBridge } from "./autofill.js";
import { isDernHost } from "./presentation.js";
import { ClosedShadowUi } from "./shadowUi.js";
import { IsolatedWebAuthnBridge } from "./webauthnBridge.js";

interface BgEnvelope<T> {
  ok: boolean;
  data?: T;
  error?: string;
}

const api = getBrowserApi();

async function sendBg<T>(req: BgRequest): Promise<T> {
  const res = await api.runtime.sendMessage<BgEnvelope<T>>(req);
  if (!res || !res.ok) {
    throw new Error(res?.error || "Background request failed");
  }
  return res.data as T;
}

// The script arrives either from the registered all-sites scripts or, on a
// user's request in the popup, from `scripting.executeScript`. It may arrive
// both ways in one page, so only the first copy starts. The marker lives in
// the content script's isolated world, which the page cannot reach.
const STARTED = Symbol.for("dern.contentMain.started");
const isolatedGlobal = globalThis as unknown as Record<symbol, boolean | undefined>;

function start(): void {
  const ui = new ClosedShadowUi(document, window, { requireTrustedEvent: true });
  const confirmationPageUrl = api.runtime.getURL("fillConfirm.html");

  const autofillBridge: AutofillBridge = {
    getFrameMatches: (pageUrl, includeCardsAndIdentities) =>
      sendBg({ kind: "bg.getFrameMatches", pageUrl, includeCardsAndIdentities }),
    getItemForFill: (vault, itemId, pageUrl, confirmationToken) =>
      sendBg<ItemDetail>({ kind: "bg.getItemForFill", vault, itemId, pageUrl, confirmationToken }),
    requestCardOrIdentityFill: (pageUrl, vault, itemId, fields) =>
      sendBg<{ token: string }>({ kind: "bg.requestCardOrIdentityFill", pageUrl, vault, itemId, fields }),
    getTotpForFill: (vault, itemId, pageUrl) =>
      sendBg<TotpResult>({ kind: "bg.getTotpForFill", vault, itemId, pageUrl }),
    copyTotpForFill: async (vault, itemId, pageUrl) => {
      await sendBg({ kind: "bg.copyTotpForFill", vault, itemId, pageUrl });
    },
    getPrefs: () => sendBg({ kind: "bg.getPrefs" }),
    stageCredentialSave: async (pageUrl, username, password, usernameFromUser) => {
      await sendBg({ kind: "bg.stageCredentialSave", pageUrl, username, password, usernameFromUser });
    },
    getPendingSave: (pageUrl) => sendBg<PendingSavePreview | null>({ kind: "bg.getPendingSave", pageUrl }),
    commitPendingSave: async (pageUrl, targetVault, mode, customName) => {
      await sendBg({ kind: "bg.commitPendingSave", pageUrl, targetVault, mode, customName });
    },
    dismissPendingSave: async () => {
      await sendBg({ kind: "bg.dismissPendingSave" });
    }
  };

  const autofill = new AutofillController(document, window, ui, autofillBridge);

  const webauthnBridge = new IsolatedWebAuthnBridge(window, ui, {
    lookupPasskeysForRp: (rpId, pageUrl, allowCredentials) =>
      sendBg<{ locked: boolean; options: PasskeyOptionSummary[] }>({
        kind: "bg.lookupPasskeysForRp",
        rpId,
        pageUrl,
        allowCredentials
      }),
    createPasskey: (pageUrl, request) =>
      sendBg<PasskeyCreatedResult>({ kind: "bg.createPasskey", pageUrl, request }),
    getPasskeyAssertion: (pageUrl, request) =>
      sendBg<PasskeyAssertionResult>({ kind: "bg.getPasskeyAssertion", pageUrl, request })
  });

  webauthnBridge.start();

  // Listen for explicit user-triggered fill commands sent from the Extension Popup
  api.runtime.onMessage.addListener((rawMsg, _sender, sendResponse) => {
    if (!rawMsg || typeof rawMsg !== "object") return false;
    const msg = rawMsg as {
      kind?: string;
      expectedOrigin?: string;
      item?: ItemDetail;
      totp?: TotpResult | null;
      value?: string;
      token?: string;
      url?: string;
      vault?: string;
      itemId?: string;
      itemKind?: string;
    };
    const isTopFrame = window.top === window;
    // Fill confirmations live in the top frame, which no embedder can hide.
    if (msg.kind === "content.showFillConfirmation" && isTopFrame) {
      if (typeof msg.token === "string" && typeof msg.url === "string" && msg.url.startsWith(confirmationPageUrl)) {
        ui.showFillConfirmation({ token: msg.token, url: msg.url });
      }
      sendResponse({ ok: true });
      return false;
    }
    if (msg.kind === "content.hideFillConfirmation" && isTopFrame) {
      if (typeof msg.token === "string") ui.hideFillConfirmation(msg.token);
      sendResponse({ ok: true });
      return false;
    }
    if (msg.kind === "content.isFillConfirmationPresented" && isTopFrame) {
      sendResponse({ presented: typeof msg.token === "string" && ui.isFillConfirmationPresented(msg.token) });
      return false;
    }
    if (msg.kind === "content.fillConfirmed" && typeof msg.token === "string") {
      void autofill
        .completeConfirmedFill(msg.token)
        .catch((err) => ui.showToast(`Fill failed: ${err instanceof Error ? err.message : String(err)}`));
      sendResponse({ ok: true });
      return false;
    }
    if (msg.kind === "content.offerCardOrIdentityFill" && isTopFrame) {
      if (msg.expectedOrigin && window.location.origin !== msg.expectedOrigin) {
        sendResponse({ ok: false, error: "origin mismatch" });
        return false;
      }
      if (
        typeof msg.vault !== "string" ||
        typeof msg.itemId !== "string" ||
        (msg.itemKind !== "#CreditCard" && msg.itemKind !== "#Identity")
      ) {
        sendResponse({ ok: false, error: "invalid fill offer" });
        return false;
      }
      void autofill
        .requestCardOrIdentityFill(autofill.getActiveAnchor(), {
          vault: msg.vault,
          itemId: msg.itemId,
          kind: msg.itemKind
        })
        .then(() => sendResponse({ ok: true }))
        .catch((err) => sendResponse({ ok: false, error: err instanceof Error ? err.message : String(err) }));
      return true;
    }
    if (msg.kind === "content.performFill" && msg.item) {
      if (msg.expectedOrigin && window.location.origin !== msg.expectedOrigin) {
        sendResponse({ ok: false, error: "origin mismatch" });
        return false;
      }
      void autofill
        .performFillWithItem(autofill.getActiveAnchor(), msg.item, msg.totp)
        .then((result) => sendResponse({ ok: true, result }))
        .catch((err) => sendResponse({ ok: false, error: err instanceof Error ? err.message : String(err) }));
      return true;
    }
    if (msg.kind === "content.fillGeneratedSecret" && typeof msg.value === "string") {
      if (msg.expectedOrigin && window.location.origin !== msg.expectedOrigin) {
        sendResponse({ ok: false, error: "origin mismatch" });
        return false;
      }
      const filledCount = autofill.fillGeneratedPassword(autofill.getActiveAnchor(), msg.value, {
        includeAnchor: false
      });
      sendResponse({ ok: true, result: { filledCount } });
      return false;
    }
    return false;
  });

  function initDomScan(): void {
    autofill.scanFrame();
    void autofill.checkAndPromptPendingSaveOnLoad();

    const observer = new MutationObserver(() => {
      autofill.scanFrame();
    });
    observer.observe(document.documentElement, { childList: true, subtree: true });

    document.addEventListener("click", (e) => {
      const target = e.target as Node | null;
      if (isDernHost(target as Element | null)) return;
      ui.hideDropdown();
    });
  }

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", initDomScan, { once: true });
  } else {
    initDomScan();
  }
}

if (!isolatedGlobal[STARTED]) {
  isolatedGlobal[STARTED] = true;
  start();
}
