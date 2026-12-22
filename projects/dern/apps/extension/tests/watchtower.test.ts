import { describe, expect, it, vi } from "vitest";
import fs from "node:fs";
import path from "node:path";
import { JSDOM } from "jsdom";
import { ExtensionBackgroundRouter, type AgentRpcClient } from "../src/background/router.js";
import { mountPopup } from "../src/popup/popup.js";
import type { StorageAreaLike } from "../src/shared/browserApi.js";
import { NonSecretPrefsStore } from "../src/shared/prefs.js";
import type {
  AgentRequest,
  AgentResponse,
  BgRequest,
  ItemDetail,
  ItemSearchResult,
  SessionConnectionState
} from "../src/shared/protocol.js";
import {
  SERVICE_DIRECTORY,
  auditItemUrls,
  evaluateItemWatchtowerRisks,
  lookupServiceSupport,
  summarizeTabWatchtowerRisks,
  type TabWatchtowerRiskSummary
} from "../src/shared/watchtower.js";

function createMemoryStorage(): { area: StorageAreaLike; raw: Record<string, unknown> } {
  const raw: Record<string, unknown> = {};
  return {
    raw,
    area: {
      async get(keys) {
        if (!keys) return { ...raw };
        const arr = Array.isArray(keys) ? keys : typeof keys === "string" ? [keys] : Object.keys(keys);
        const out: Record<string, unknown> = {};
        for (const k of arr) {
          if (k in raw) out[k] = raw[k];
        }
        return out;
      },
      async set(items) {
        Object.assign(raw, items);
      },
      async remove(keys) {
        const arr = Array.isArray(keys) ? keys : [keys];
        for (const k of arr) delete raw[k];
      }
    }
  };
}

function makeUnlockedState(): SessionConnectionState {
  return {
    connected: true,
    paired: true,
    pairingRequired: false,
    sessionId: "sid-wt-1",
    sasCode: "112233",
    origin: "chrome-extension://abcdefghijklmnopabcdefghijklmnop/",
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
  };
}

describe("Watchtower Non-Secret Risk Banner, Background RPCs & Upgraded Popup", () => {
  it("looks up 2fa.directory domains via PSL and catches HTTP-only / missing-HTTPS URLs", () => {
    let prev = "";
    for (const entry of SERVICE_DIRECTORY) {
      expect(entry.domain > prev).toBe(true);
      prev = entry.domain;
    }

    const gh = lookupServiceSupport("https://gist.github.com/login");
    expect(gh?.domain).toBe("github.com");
    expect(gh?.supportsTotp).toBe(true);

    const aws = lookupServiceSupport("https://us-east-1.console.aws.amazon.com");
    expect(aws?.domain).toBe("aws.amazon.com");

    expect(lookupServiceSupport("https://evil-github.com/login")).toBeNull();
    expect(lookupServiceSupport("androidapp://com.github.android")).toBeNull();

    const hits = auditItemUrls(
      [
        "http://legacy.example.com/login",
        "app.example.org/signin",
        "androidapp://com.example.app",
        "http://localhost:3000"
      ],
      false
    );
    expect(hits).toEqual([
      { url: "http://legacy.example.com/login", kind: "insecureHttpOnly" },
      { url: "app.example.org/signin", kind: "missingHttpsScheme" }
    ]);
  });

  it("evaluates Watchtower risks in background without leaking secrets and falls back to summary metadata", async () => {
    const { area, raw } = createMemoryStorage();
    const prefsStore = new NonSecretPrefsStore(area);
    const state = makeUnlockedState();

    const items: ItemSearchResult[] = [
      {
        vault: "v1",
        itemId: "gh-1",
        name: "GitHub Main",
        kind: "#Login",
        tags: [],
        urls: ["https://github.com", "http://github.com"],
        favorite: false,
        archived: false,
        trashed: false,
        hasTotp: false,
        updatedAt: 100
      },
      {
        vault: "v1",
        itemId: "gh-2",
        name: "GitHub Legacy",
        kind: "#Login",
        tags: [],
        urls: ["https://gist.github.com"],
        favorite: false,
        archived: false,
        trashed: false,
        hasTotp: true,
        updatedAt: 90,
        needsRotation: true,
        weakPassword: true
      }
    ];

    const detailMap: Record<string, ItemDetail> = {
      "gh-1": {
        vault: "v1",
        itemId: "gh-1",
        name: "GitHub Main",
        kind: "#Login",
        version: 1,
        fields: { username: "alice", password: "P@ssw0rd!SecretValue" },
        evaluated: {},
        notes: null,
        tags: [],
        favorite: false,
        archived: false,
        needsRotation: false,
        urls: [
          { url: "https://github.com", mode: "domain" },
          { url: "http://github.com", mode: "domain" }
        ],
        sections: []
      }
    };

    const tabSenderSpy = vi.fn().mockResolvedValue({ ok: true, result: { filledCount: 2 } });
    let activeTabUrl = "https://github.com/login";
    let failGetItem = false;

    const client: AgentRpcClient = {
      connect: async () => state,
      disconnect: () => undefined,
      getState: () => state,
      syncStatus: async () => state,
      confirmPairingOnWire: async () => true,
      onStateChange: () => () => undefined,
      call: async (req: AgentRequest): Promise<AgentResponse> => {
        if (req.op === "searchItems") {
          return { status: "searchResults", items };
        }
        if (req.op === "getItem") {
          if (failGetItem || !detailMap[req.name_or_id]) {
            return { status: "error", code: "notFound", message: "unavailable" };
          }
          return { status: "item", ...detailMap[req.name_or_id]! };
        }
        return { status: "ok" };
      }
    };

    const router = new ExtensionBackgroundRouter({
      client,
      prefsStore,
      activeTabQuery: async () => ({ id: 42, url: activeTabUrl } as chrome.tabs.Tab),
      activeTabSender: tabSenderSpy
    });

    // Rejects non-extension-page callers
    await expect(
      router.handleMessage(
        { kind: "bg.getTabWatchtowerRisks" },
        { isExtensionPage: false, senderUrl: "https://github.com/login", tabId: 42, frameId: 0 }
      )
    ).rejects.toThrow(/restricted/i);

    await expect(
      router.handleMessage(
        { kind: "bg.fillGeneratedInActiveTab", value: "TestSecret!99" },
        { isExtensionPage: false, senderUrl: "https://github.com/login", tabId: 42, frameId: 0 }
      )
    ).rejects.toThrow(/restricted/i);

    // 1. Combined getItem + summary fallback flags
    const summary = (await router.handleMessage(
      { kind: "bg.getTabWatchtowerRisks" },
      { isExtensionPage: true }
    )) as TabWatchtowerRiskSummary;

    expect(summary.origin).toBe("https://github.com");
    expect(summary.totalMatchingItems).toBe(2);
    expect(summary.flaggedItems).toHaveLength(2);
    expect(summary.counts).toEqual({
      weakPassword: 2,
      insecureUrl: 1,
      needsRotation: 1,
      missingTwoFactor: 1
    });
    expect(summary.headline).toContain("Watchtower: 2 logins flagged");

    const serialized = JSON.stringify(summary);
    expect(serialized).not.toContain("P@ssw0rd!SecretValue");
    expect(JSON.stringify(raw)).not.toContain("P@ssw0rd!SecretValue");

    // 2. When getItem fails completely, gracefully falls back to ItemSearchResult metadata
    failGetItem = true;
    const fallbackSummary = (await router.handleMessage(
      { kind: "bg.getTabWatchtowerRisks" },
      { isExtensionPage: true }
    )) as TabWatchtowerRiskSummary;
    expect(fallbackSummary.flaggedItems).toHaveLength(2);
    expect(fallbackSummary.counts.insecureUrl).toBe(1);
    expect(fallbackSummary.counts.missingTwoFactor).toBe(1);
    expect(fallbackSummary.counts.weakPassword).toBe(1);
    expect(fallbackSummary.counts.needsRotation).toBe(1);

    // 3. bg.fillGeneratedInActiveTab dispatches cleanly on HTTPS/localhost and blocks insecure HTTP
    await router.handleMessage(
      { kind: "bg.fillGeneratedInActiveTab", value: "GeneratedSecret!99" },
      { isExtensionPage: true }
    );
    expect(tabSenderSpy).toHaveBeenCalledWith(42, {
      kind: "content.fillGeneratedSecret",
      expectedOrigin: "https://github.com",
      value: "GeneratedSecret!99"
    });

    activeTabUrl = "http://insecure.example.com/login";
    await expect(
      router.handleMessage(
        { kind: "bg.fillGeneratedInActiveTab", value: "GeneratedSecret!99" },
        { isExtensionPage: true }
      )
    ).rejects.toThrow(/strict HTTPS\/localhost/i);

    // Direct helper check for HTTP-only item
    const httpOnlyRisk = evaluateItemWatchtowerRisks({
      vault: "v1",
      itemId: "legacy",
      name: "Legacy Portal",
      kind: "#Login",
      tags: [],
      urls: ["http://legacy.example.com"],
      favorite: false,
      archived: false,
      trashed: false,
      hasTotp: true,
      updatedAt: 10
    });
    expect(httpOnlyRisk?.risks).toEqual(["insecureUrl"]);
    expect(httpOnlyRisk?.highestSeverity).toBe("high");
  });

  it("renders non-secret Watchtower banner/badges and drives all 4 Generator presets + Fill in Page in popup", async () => {
    const htmlPath = path.resolve(import.meta.dirname, "../src/popup/popup.html");
    const html = fs.readFileSync(htmlPath, "utf8");
    const dom = new JSDOM(html, { url: "chrome-extension://abcdefghijklmnopabcdefghijklmnop/popup.html" });
    const doc = dom.window.document;

    const sentRequests: BgRequest[] = [];
    const copiedTexts: string[] = [];
    const closeSpy = vi.fn();

    const riskReport: TabWatchtowerRiskSummary = summarizeTabWatchtowerRisks("https://github.com", [
      {
        summary: {
          vault: "v1",
          itemId: "gh-1",
          name: "GitHub",
          kind: "#Login",
          tags: [],
          urls: ["https://github.com"],
          favorite: false,
          archived: false,
          trashed: false,
          hasTotp: false,
          updatedAt: 100
        },
        detail: {
          vault: "v1",
          itemId: "gh-1",
          name: "GitHub",
          kind: "#Login",
          version: 1,
          fields: { username: "alice", password: "password123456" },
          evaluated: {},
          notes: null,
          tags: [],
          favorite: false,
          archived: false,
          needsRotation: true,
          urls: [{ url: "https://github.com", mode: "domain" }],
          sections: []
        }
      }
    ]);

    const sendBg = async <T>(req: BgRequest): Promise<T> => {
      sentRequests.push(req);
      switch (req.kind) {
        case "bg.getState":
          return makeUnlockedState() as T;
        case "bg.searchItems":
          return [
            {
              vault: "v1",
              itemId: "gh-1",
              name: "GitHub",
              kind: "#Login",
              tags: [],
              urls: ["https://github.com"],
              favorite: false,
              archived: false,
              trashed: false,
              hasTotp: false,
              updatedAt: 100
            }
          ] as T;
        case "bg.listVaults":
          return [{ vault: "v1", name: "Personal", epoch: 1, role: "owner", itemCount: 1 }] as T;
        case "bg.listProfiles":
          return {
            profiles: [
              {
                did: "did:plc:alice",
                label: "Personal",
                active: true,
                state: "active",
                deviceId: "dev-1",
                hasSession: true
              }
            ],
            active_did: "did:plc:alice"
          } as T;
        case "bg.getPrefs":
          return { autoCopyTotp: true, showInlineIcons: true, defaultVault: null } as T;
        case "bg.getTabWatchtowerRisks":
          return riskReport as T;
        case "bg.fillGeneratedInActiveTab":
          return { filledCount: 2 } as T;
        default:
          return undefined as T;
      }
    };

    const controller = await mountPopup({
      doc,
      sendBg,
      getActiveTabUrl: async () => "https://github.com/signup",
      copyToClipboard: async (t) => {
        copiedTexts.push(t);
      },
      closePopup: closeSpy
    });

    // Wait for async loadUnlockedWorkspace() to settle
    await new Promise((r) => setTimeout(r, 20));

    // Watchtower banner and card badges render with zero secrets
    const banner = doc.getElementById("watchtower-banner")!;
    expect(banner.classList.contains("hidden")).toBe(false);
    expect(banner.textContent).toContain("Watchtower: 1 login flagged");
    expect(doc.body.textContent).not.toContain("password123456");

    const card = doc.querySelector('.item-card[data-item-id="gh-1"]')!;
    expect(card.textContent).toContain("Weak password");
    expect(card.textContent).toContain("Rotate password");
    expect(card.textContent).toContain("2FA available");

    // Switch to Generator tab
    const genTabBtn = doc.getElementById("tab-gen") as HTMLButtonElement;
    genTabBtn.click();
    expect(doc.getElementById("panel-gen")!.classList.contains("hidden")).toBe(false);

    // 1. Password preset + ambiguous toggle + strength meter
    const entropyBadge = doc.getElementById("gen-entropy")!;
    expect(entropyBadge.textContent).toMatch(/Strong/i);
    const initialPw = controller.getGeneratedValue();
    expect(initialPw.length).toBe(20);
    expect(/[0O1lI]/.test(initialPw)).toBe(false);

    // 2. Passphrase preset
    (doc.getElementById("gen-preset-passphrase") as HTMLButtonElement).click();
    const phrase = controller.getGeneratedValue();
    expect(phrase.split("-")).toHaveLength(6);
    expect(entropyBadge.textContent).toMatch(/Good • 72 bits/i);

    // 3. PIN preset
    (doc.getElementById("gen-preset-pin") as HTMLButtonElement).click();
    const pin = controller.getGeneratedValue();
    expect(pin).toMatch(/^\d{6}$/);
    expect(entropyBadge.textContent).toMatch(/Weak/i);

    // 4. Token preset (with prefix)
    (doc.getElementById("gen-preset-token") as HTMLButtonElement).click();
    const prefixInput = doc.getElementById("gen-token-prefix") as HTMLInputElement;
    prefixInput.value = "dern_";
    prefixInput.dispatchEvent(new dom.window.Event("input"));
    const token = controller.getGeneratedValue();
    expect(token.startsWith("dern_")).toBe(true);
    expect(entropyBadge.textContent).toMatch(/Strong • 256 bits/i);

    // Copy & Fill in Page
    (doc.getElementById("gen-copy-btn") as HTMLButtonElement).click();
    expect(sentRequests).toContainEqual({ kind: "bg.copySecret", text: token });
    // The browser's clipboard would keep the secret for good.
    expect(copiedTexts).toEqual([]);

    (doc.getElementById("gen-fill-btn") as HTMLButtonElement).click();
    await new Promise((r) => setTimeout(r, 15));
    expect(sentRequests).toContainEqual({
      kind: "bg.fillGeneratedInActiveTab",
      value: token
    });
    expect(closeSpy).toHaveBeenCalledTimes(1);

    controller.destroy();
  });
});
