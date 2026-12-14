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

function createRouter(now: () => number = () => 1_000): ExtensionBackgroundRouter {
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

  it("releases a card or identity only to the frame and origin it was just offered to, once", async () => {
    let clock = 1_000;
    const router = createRouter(() => clock);
    const shopFrame = { isExtensionPage: false, senderUrl: "https://shop.example/checkout", tabId: 3, frameId: 0 };
    const request = (itemId: string, sender = shopFrame, pageUrl = "https://shop.example/checkout") =>
      router.handleMessage({ kind: "bg.getItemForFill", vault: "v1", itemId, pageUrl }, sender);

    // Without a suggestion list, a frame cannot pull a card by id.
    await expect(request("visa")).rejects.toThrow(/not available to this origin/i);

    const offer = (await router.handleMessage(
      { kind: "bg.getFrameMatches", pageUrl: "https://shop.example/checkout", includeCardsAndIdentities: true },
      shopFrame
    )) as { matches: Array<{ itemId: string }> };
    expect(offer.matches.map((m) => m.itemId)).toEqual(expect.arrayContaining(["visa", "home"]));

    // Another frame in the same tab cannot redeem that offer.
    await expect(
      request("visa", { ...shopFrame, senderUrl: "https://ads.example/frame", frameId: 9 }, "https://ads.example/frame")
    ).rejects.toThrow(/not available to this origin/i);

    const released = (await request("visa")) as ItemDetail;
    expect(released.fields.number).toBe("4111111111111111");

    // The offer is spent after one release.
    await expect(request("home")).rejects.toThrow(/not available to this origin/i);

    // An offer expires.
    await router.handleMessage(
      { kind: "bg.getFrameMatches", pageUrl: "https://shop.example/checkout", includeCardsAndIdentities: true },
      shopFrame
    );
    clock += 10 * 60_000;
    await expect(request("home")).rejects.toThrow(/not available to this origin/i);

    // Navigating the tab drops its offers.
    await router.handleMessage(
      { kind: "bg.getFrameMatches", pageUrl: "https://shop.example/checkout", includeCardsAndIdentities: true },
      shopFrame
    );
    router.clearTabSaves(3);
    await expect(request("home")).rejects.toThrow(/not available to this origin/i);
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
});
