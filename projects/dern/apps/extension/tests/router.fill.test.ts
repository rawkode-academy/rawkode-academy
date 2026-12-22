import { describe, expect, it } from "vitest";
import { AgentProtocolError } from "../src/shared/protocol.js";
import { ExtensionBackgroundRouter, type AgentRpcClient } from "../src/background/router.js";
import type { StorageAreaLike } from "../src/shared/browserApi.js";
import { NonSecretPrefsStore } from "../src/shared/prefs.js";
import type {
  AgentRequest,
  AgentResponse,
  ItemDetail,
  ItemSearchResult,
  SessionConnectionState
} from "../src/shared/protocol.js";

function memoryStorage(): StorageAreaLike {
  const raw: Record<string, unknown> = {};
  return {
    async get() {
      return { ...raw };
    },
    async set(items) {
      Object.assign(raw, items);
    },
    async remove(keys) {
      for (const key of Array.isArray(keys) ? keys : [keys]) delete raw[key];
    }
  };
}

function detail(itemId: string, name: string, kind: string, fields: Record<string, string>, url?: string): ItemDetail {
  return {
    vault: "v1",
    itemId,
    name,
    kind,
    version: 1,
    fields,
    evaluated: {},
    notes: null,
    tags: [],
    favorite: false,
    archived: false,
    needsRotation: false,
    urls: url ? [{ url, mode: "domain" }] : [],
    sections: []
  } as ItemDetail;
}

const items: ItemDetail[] = [
  detail("bank-login", "Secret Bank Login", "#Login", { username: "alice", password: "pw" }, "https://bank.example"),
  detail("visa", "Visa", "#CreditCard", { number: "4111111111111111", cvc: "123", expiry: "01/30" }),
  detail("home", "Home Identity", "#Identity", { firstName: "Alice", phone: "+100" })
];

function searchResult(item: ItemDetail): ItemSearchResult {
  return {
    vault: item.vault,
    itemId: item.itemId,
    name: item.name,
    kind: item.kind,
    tags: [],
    urls: item.urls.map((u) => u.url),
    favorite: false,
    archived: false,
    trashed: false,
    hasTotp: false,
    updatedAt: 1
  } as ItemSearchResult;
}

/** Every request the router sent to the agent in the current test. */
const agentCalls: AgentRequest[] = [];

function createRouter(
  now: () => number = () => 1_000,
  frameSender?: (tabId: number, frameId: number, message: unknown) => Promise<unknown>,
  activeTab?: {
    query: () => Promise<chrome.tabs.Tab | null>;
    send: (tabId: number, message: unknown) => Promise<unknown>;
    prepare?: (tabId: number) => Promise<void>;
  }
): ExtensionBackgroundRouter {
  const state: SessionConnectionState = {
    connected: true,
    paired: true,
    pairingRequired: false,
    sessionId: "sid",
    sasCode: null,
    origin: null,
    lastError: null,
    agentStatus: {
      unlocked: true,
      activeDid: "did:plc:alice",
      activeLabel: "Personal",
      profileCount: 1,
      idleTtlSecs: 900,
      idleRemainingSecs: 880,
      lastLockReason: null,
      pairedNmhSessions: 1,
      socketPath: "/tmp/dern.sock",
      version: "0.1.0"
    }
  } as SessionConnectionState;
  const client: AgentRpcClient = {
    connect: async () => state,
    disconnect: () => undefined,
    getState: () => state,
    syncStatus: async () => state,
    confirmPairingOnWire: async () => true,
    onStateChange: () => () => undefined,
    call: async (req: AgentRequest): Promise<AgentResponse> => {
      agentCalls.push(req);
      if (req.op === "getTotp") {
        return { status: "totp", code: "492817", period: 30, remaining: 20 } as AgentResponse;
      }
      if (req.op === "searchItems") {
        return { status: "searchResults", items: items.map(searchResult) } as AgentResponse;
      }
      if (req.op === "getItem") {
        if (req.name_or_id === "agent-times-out") {
          throw new AgentProtocolError("internal", "NMH request timed out reading agent-times-out");
        }
        const found = items.find((i) => i.itemId === req.name_or_id);
        if (!found) throw new AgentProtocolError("notFound", `item ${req.name_or_id} not found`);
        return { status: "item", ...found } as AgentResponse;
      }
      return { status: "ok" } as AgentResponse;
    }
  };
  return new ExtensionBackgroundRouter({
    client,
    prefsStore: new NonSecretPrefsStore(memoryStorage()),
    frameSender,
    activeTabQuery: activeTab?.query,
    activeTabSender: activeTab?.send,
    prepareTab: activeTab?.prepare,
    now
  });
}

async function errorMessageOf(promise: Promise<unknown>): Promise<string> {
  try {
    await promise;
  } catch (err) {
    return err instanceof Error ? err.message : String(err);
  }
  throw new Error("expected the request to fail");
}

const evilFrame = { isExtensionPage: false, senderUrl: "https://evil.example/page", tabId: 7, frameId: 0 };

describe("Background fill releases", () => {
  it("refuses a mismatched or unknown item with one message that names no item", async () => {
    const router = createRouter();
    const mismatched = await errorMessageOf(
      router.handleMessage(
        { kind: "bg.getItemForFill", vault: "v1", itemId: "bank-login", pageUrl: "https://evil.example/page" },
        evilFrame
      )
    );
    const unknown = await errorMessageOf(
      router.handleMessage(
        { kind: "bg.getItemForFill", vault: "v1", itemId: "does-not-exist", pageUrl: "https://evil.example/page" },
        evilFrame
      )
    );
    expect(mismatched).not.toContain("Secret Bank Login");
    expect(mismatched).toBe(unknown);

    const totpMismatched = await errorMessageOf(
      router.handleMessage(
        { kind: "bg.getTotpForFill", vault: "v1", itemId: "bank-login", pageUrl: "https://evil.example/page" },
        evilFrame
      )
    );
    const totpUnknown = await errorMessageOf(
      router.handleMessage(
        { kind: "bg.getTotpForFill", vault: "v1", itemId: "does-not-exist", pageUrl: "https://evil.example/page" },
        evilFrame
      )
    );
    expect(totpMismatched).toBe(totpUnknown);
  });

  it("copies secrets through the agent, and only for the popup or a matching page", async () => {
    const router = createRouter();
    agentCalls.length = 0;
    const popup = { isExtensionPage: true, senderUrl: "chrome-extension://dern/popup.html" };
    await router.handleMessage({ kind: "bg.copySecret", text: "s3cret" }, popup);
    expect(agentCalls).toContainEqual({ op: "copySecret", text: "s3cret" });

    agentCalls.length = 0;
    await errorMessageOf(router.handleMessage({ kind: "bg.copySecret", text: "planted" }, evilFrame));
    await errorMessageOf(
      router.handleMessage(
        { kind: "bg.copyTotpForFill", vault: "v1", itemId: "bank-login", pageUrl: "https://evil.example/page" },
        evilFrame
      )
    );
    expect(agentCalls.filter((call) => call.op === "copySecret")).toEqual([]);

    const bankFrame = { isExtensionPage: false, senderUrl: "https://bank.example/login", tabId: 7, frameId: 0 };
    await router.handleMessage(
      { kind: "bg.copyTotpForFill", vault: "v1", itemId: "bank-login", pageUrl: "https://bank.example/login" },
      bankFrame
    );
    expect(agentCalls).toContainEqual({ op: "copySecret", text: "492817" });
  });

  it("releases a card or identity only after the user approves it in the confirmation page", async () => {
    let clock = 1_000;
    const sent: Array<{ tabId: number; frameId: number; message: { kind: string; token?: string; url?: string } }> = [];
    let presented = true;
    const router = createRouter(
      () => clock,
      async (tabId, frameId, message) => {
        const typed = message as { kind: string; token?: string; url?: string };
        sent.push({ tabId, frameId, message: typed });
        if (typed.kind === "content.isFillConfirmationPresented") return { presented };
        return { ok: true };
      }
    );
    // A card form in a payment frame (frame 4) of a shop's tab.
    const paymentFrame = { isExtensionPage: false, senderUrl: "https://pay.example/card", tabId: 3, frameId: 4 };
    const pageUrl = "https://pay.example/card";
    const offerList = () =>
      router.handleMessage({ kind: "bg.getFrameMatches", pageUrl, includeCardsAndIdentities: true }, paymentFrame);
    const ask = (itemId: string, sender = paymentFrame) =>
      router.handleMessage(
        { kind: "bg.requestCardOrIdentityFill", pageUrl, vault: "v1", itemId, fields: ["Card number"] },
        sender
      ) as Promise<{ token: string }>;
    const collect = (itemId: string, confirmationToken?: string, sender = paymentFrame) =>
      router.handleMessage({ kind: "bg.getItemForFill", vault: "v1", itemId, pageUrl, confirmationToken }, sender);
    const confirmationPage = {
      isExtensionPage: false,
      isFillConfirmationPage: true,
      senderUrl: "chrome-extension://dern/fillConfirm.html",
      tabId: 3,
      frameId: 11
    };

    // Without a suggestion list, a frame cannot even ask.
    await expect(ask("visa")).rejects.toThrow(/not available to this origin/i);
    await offerList();
    // A frame, or a compromised content script, cannot pull the card itself:
    // asking and listing again releases nothing.
    for (let attempt = 0; attempt < 3; attempt += 1) {
      await offerList();
      const { token } = await ask("visa");
      await expect(collect("visa", token)).rejects.toThrow(/not available to this origin/i);
    }
    await expect(collect("visa")).rejects.toThrow(/not available to this origin/i);

    const { token } = await ask("visa");
    // The top frame (frame 0) is asked to show the confirmation page.
    expect(sent.at(-1)).toMatchObject({
      tabId: 3,
      frameId: 0,
      message: { kind: "content.showFillConfirmation", token, url: `fillConfirm.html#${token}` }
    });

    // Only the confirmation page in that tab may read or answer it.
    await expect(
      router.handleMessage({ kind: "bg.getFillConfirmation", token }, { ...paymentFrame })
    ).rejects.toThrow(/only the fill confirmation page/i);
    await expect(
      router.handleMessage({ kind: "bg.answerFillConfirmation", token, approved: true }, { ...confirmationPage, tabId: 8 })
    ).rejects.toThrow(/expired/i);
    expect(await router.handleMessage({ kind: "bg.getFillConfirmation", token }, confirmationPage)).toEqual({
      itemName: "Visa",
      itemKind: "#CreditCard",
      origin: "https://pay.example",
      fields: ["Card number"]
    });

    // A click on a confirmation the top frame did not see presented is refused.
    presented = false;
    await expect(
      router.handleMessage({ kind: "bg.answerFillConfirmation", token, approved: true }, confirmationPage)
    ).rejects.toThrow(/not visible/i);
    await expect(collect("visa", token)).rejects.toThrow(/not available to this origin/i);

    presented = true;
    await router.handleMessage({ kind: "bg.answerFillConfirmation", token, approved: true }, confirmationPage);
    expect(sent.at(-1)).toMatchObject({ tabId: 3, frameId: 4, message: { kind: "content.fillConfirmed", token } });

    // The approval names one item for one frame.
    await expect(collect("home", token)).rejects.toThrow(/not available to this origin/i);
    const { token: second } = await ask("visa");
    await router.handleMessage({ kind: "bg.answerFillConfirmation", token: second, approved: true }, confirmationPage);
    // Another frame of the same origin in the tab cannot use it.
    await expect(collect("visa", second, { ...paymentFrame, frameId: 9 })).rejects.toThrow(
      /not available to this origin/i
    );

    const { token: third } = await ask("visa");
    await router.handleMessage({ kind: "bg.answerFillConfirmation", token: third, approved: true }, confirmationPage);
    const released = (await collect("visa", third)) as ItemDetail;
    expect(released.fields.number).toBe("4111111111111111");
    // An approval is used once.
    await expect(collect("visa", third)).rejects.toThrow(/not available to this origin/i);

    // A user who takes a while to choose can still ask: the list stays valid
    // for longer than the old two minutes, and failed attempts do not spend it.
    clock += 5 * 60_000;
    await expect(ask("home")).resolves.toHaveProperty("token");
    clock += 20 * 60_000;
    await expect(ask("home")).rejects.toThrow(/not available to this origin/i);

    // Navigating the tab drops its offers and confirmations.
    await offerList();
    const { token: dropped } = await ask("home");
    router.clearTabSaves(3);
    await expect(
      router.handleMessage({ kind: "bg.answerFillConfirmation", token: dropped, approved: true }, confirmationPage)
    ).rejects.toThrow(/expired/i);
    await expect(ask("home")).rejects.toThrow(/not available to this origin/i);
  });

  it("reports agent failures as themselves, not as an unavailable item, and without the item", async () => {
    const router = createRouter();
    for (const kind of ["bg.getItemForFill", "bg.getTotpForFill"] as const) {
      let failure: unknown = null;
      try {
        await router.handleMessage(
          { kind, vault: "v1", itemId: "agent-times-out", pageUrl: "https://bank.example/login" },
          { ...evilFrame, senderUrl: "https://bank.example/login" }
        );
      } catch (err) {
        failure = err;
      }
      expect(failure).toBeInstanceOf(AgentProtocolError);
      expect((failure as AgentProtocolError).code).toBe("internal");
      expect((failure as Error).message).not.toMatch(/not available to this origin/i);
      expect((failure as Error).message).not.toContain("agent-times-out");
    }
  });

  it("puts the content script into the tab before a popup fill reaches it", async () => {
    const events: string[] = [];
    const router = createRouter(
      () => 1_000,
      undefined,
      {
        query: async () => ({ id: 7, url: "https://bank.example/login" }) as chrome.tabs.Tab,
        prepare: async (tabId) => {
          events.push(`prepare ${tabId}`);
        },
        send: async (tabId, message) => {
          events.push(`send ${tabId} ${(message as { kind: string }).kind}`);
          return { ok: true };
        }
      }
    );
    const popup = { isExtensionPage: true, senderUrl: "chrome-extension://dern/popup.html" };
    await router.handleMessage({ kind: "bg.triggerActiveTabFill", vault: "v1", itemId: "bank-login" }, popup);
    await router.handleMessage({ kind: "bg.fillGeneratedInActiveTab", value: "generated" }, popup);
    expect(events).toEqual([
      "prepare 7",
      "send 7 content.performFill",
      "prepare 7",
      "send 7 content.fillGeneratedSecret"
    ]);
  });

  it("asks the page to confirm the fields when the popup fills a card, instead of sending the card", async () => {
    const toTab: unknown[] = [];
    const router = createRouter(
      () => 1_000,
      async () => ({ presented: true }),
      {
        query: async () => ({ id: 5, url: "https://shop.example/checkout" }) as chrome.tabs.Tab,
        send: async (_tabId, message) => {
          toTab.push(message);
          return { ok: true };
        }
      }
    );
    const popup = { isExtensionPage: true, senderUrl: "chrome-extension://dern/popup.html" };
    await router.handleMessage({ kind: "bg.triggerActiveTabFill", vault: "v1", itemId: "visa" }, popup);
    expect(toTab).toEqual([
      {
        kind: "content.offerCardOrIdentityFill",
        expectedOrigin: "https://shop.example",
        vault: "v1",
        itemId: "visa",
        itemKind: "#CreditCard"
      }
    ]);
    expect(JSON.stringify(toTab)).not.toContain("4111111111111111");
    // The top frame may now ask the user to confirm that card.
    const topFrame = { isExtensionPage: false, senderUrl: "https://shop.example/checkout", tabId: 5, frameId: 0 };
    await expect(
      router.handleMessage(
        {
          kind: "bg.requestCardOrIdentityFill",
          pageUrl: "https://shop.example/checkout",
          vault: "v1",
          itemId: "visa",
          fields: ["Card number"]
        },
        topFrame
      )
    ).resolves.toHaveProperty("token");
  });
});
