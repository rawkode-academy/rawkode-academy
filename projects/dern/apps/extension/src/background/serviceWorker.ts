import { NmhClient } from "../native/nmh.js";
import { getBrowserApi } from "../shared/browserApi.js";
import { NonSecretPrefsStore } from "../shared/prefs.js";
import { AgentProtocolError, type BgRequest } from "../shared/protocol.js";
import { ExtensionBackgroundRouter, type TrustedSenderContext } from "./router.js";
import { browserSiteAccess, injectOnDemand, syncSiteAccess } from "./siteAccess.js";

const SYNC_ALARM_NAME = "dern.agentSync";
const FILL_CONFIRMATION_PAGE = "fillConfirm.html";

const api = getBrowserApi();
const nmhClient = new NmhClient();
const prefsStore = new NonSecretPrefsStore(api.storage?.local ?? null);

// Raw browser namespace, for the APIs `getBrowserApi` does not wrap.
const rawChrome = (globalThis as unknown as { chrome?: typeof chrome; browser?: typeof chrome }).browser ??
  (globalThis as unknown as { chrome?: typeof chrome }).chrome;
const siteAccess = browserSiteAccess(
  (rawChrome ?? {}) as unknown as Parameters<typeof browserSiteAccess>[0]
);

const router = new ExtensionBackgroundRouter({
  client: nmhClient,
  prefsStore,
  activeTabQuery: async () => {
    if (!api.tabs) return null;
    const tabs = await api.tabs.query({ active: true, currentWindow: true });
    return tabs[0] ?? null;
  },
  prepareTab: (tabId) => injectOnDemand(siteAccess, tabId),
  activeTabSender: async (tabId, message) => {
    if (!api.tabs) throw new Error("tabs API unavailable");
    return api.tabs.sendMessage(tabId, message, { frameId: 0 });
  },
  frameSender: async (tabId, frameId, message) => {
    if (!api.tabs) throw new Error("tabs API unavailable");
    return api.tabs.sendMessage(tabId, message, { frameId });
  },
  confirmationUrl: (token) => `${api.runtime.getURL(FILL_CONFIRMATION_PAGE)}#${token}`
});

function buildTrustedSender(sender: chrome.runtime.MessageSender): TrustedSenderContext {
  const popupUrl = api.runtime.getURL("popup.html");
  const senderUrl = sender.url ?? "";
  const isSameExtension = !sender.id || sender.id === api.runtime.id;
  const isExtensionPage = isSameExtension && senderUrl.startsWith(popupUrl);
  const isFillConfirmationPage =
    isSameExtension && senderUrl.startsWith(api.runtime.getURL(FILL_CONFIRMATION_PAGE));

  return {
    isExtensionPage,
    isFillConfirmationPage,
    senderUrl: sender.url,
    tabId: sender.tab?.id,
    frameId: sender.frameId
  };
}

api.runtime.onMessage.addListener((rawMsg, sender, sendResponse) => {
  if (!rawMsg || typeof rawMsg !== "object" || typeof (rawMsg as BgRequest).kind !== "string") {
    return false;
  }
  const msg = rawMsg as BgRequest;
  if (!msg.kind.startsWith("bg.")) {
    return false;
  }
  if (sender.id && api.runtime.id && sender.id !== api.runtime.id) {
    sendResponse({ ok: false, error: "unauthorized extension sender", code: "unauthorized" });
    return false;
  }

  const ctx = buildTrustedSender(sender);
  void router
    .handleMessage(msg, ctx)
    .then((data) => {
      sendResponse({ ok: true, data });
    })
    .catch((err) => {
      const code = err instanceof AgentProtocolError ? err.code : "internal";
      const message = err instanceof Error ? err.message : String(err);
      sendResponse({ ok: false, code, error: message });
    });

  return true;
});

// Keep agent lock/unlock state synchronized periodically without storing secrets.
if (api.alarms) {
  try {
    void api.alarms.create(SYNC_ALARM_NAME, { periodInMinutes: 1 });
  } catch {
    // Ignore if alarms unsupported
  }
  api.alarms.onAlarm.addListener((alarm) => {
    if (alarm.name === SYNC_ALARM_NAME) {
      void nmhClient.syncStatus().catch(() => undefined);
    }
  });
}

// Clear any pending in-memory credential captures when a tab navigates or closes.
// Without the `tabs` permission `changeInfo.url` is absent, so a new load counts.
if (rawChrome?.tabs?.onRemoved) {
  rawChrome.tabs.onRemoved.addListener((tabId) => {
    router.clearTabSaves(tabId);
  });
}
if (rawChrome?.tabs?.onUpdated) {
  rawChrome.tabs.onUpdated.addListener((tabId, changeInfo) => {
    if (changeInfo.url || changeInfo.status === "loading") {
      router.clearTabSaves(tabId);
    }
  });
}

// Inline autofill and passkeys run on every page only while the user has
// granted the optional all-sites permission.
function refreshSiteAccess(): void {
  void syncSiteAccess(siteAccess).catch(() => undefined);
}
rawChrome?.permissions?.onAdded?.addListener(refreshSiteAccess);
rawChrome?.permissions?.onRemoved?.addListener(refreshSiteAccess);

api.runtime.onInstalled?.addListener(() => {
  refreshSiteAccess();
  void nmhClient.syncStatus().catch(() => undefined);
});
api.runtime.onStartup?.addListener(() => {
  refreshSiteAccess();
  void nmhClient.syncStatus().catch(() => undefined);
});
