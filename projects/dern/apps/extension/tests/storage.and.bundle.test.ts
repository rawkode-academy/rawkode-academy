import { describe, expect, it } from "vitest";
import { createHash } from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { buildAll, CHROMIUM_EXTENSION_ID, CHROMIUM_EXTENSION_KEY } from "../scripts/build.mjs";
import { ExtensionBackgroundRouter, type AgentRpcClient } from "../src/background/router.js";
import type { StorageAreaLike } from "../src/shared/browserApi.js";
import { NonSecretPrefsStore } from "../src/shared/prefs.js";
import { generatePassphrase, generatePassword } from "../src/shared/passwordGen.js";
import type { AgentRequest, AgentResponse, SessionConnectionState } from "../src/shared/protocol.js";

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

describe("Zero-Secrets Browser Storage, Background Router Isolation & Bundle Integrity", () => {
  it("rejects any secret-like key from entering chrome.storage and never stores secrets", async () => {
    const { area, raw } = createMemoryStorage();
    const store = new NonSecretPrefsStore(area);

    await store.savePrefs({ autoCopyTotp: false, showInlineIcons: true, defaultVault: "Personal" });
    await store.savePairingStatus({
      sessionId: "sess-123",
      origin: "chrome-extension://abcdefghijklmnopabcdefghijklmnop/",
      paired: true,
      updatedAt: 1_700_000_000
    });

    const serialized = JSON.stringify(raw);
    expect(serialized).not.toMatch(/password|totpSecret|"totp"|secret|privateKey|sasCode|c2s|s2c/i);

    await expect(
      store.savePrefs({ password: "leak" } as unknown as Record<string, unknown>)
    ).rejects.toThrow(/Security violation/i);
    await expect(
      store.savePrefs({ totpSecret: "JBSWY3DPEHPK3PXP" } as unknown as Record<string, unknown>)
    ).rejects.toThrow(/Security violation/i);
    await expect(
      store.savePrefs({ totp: "JBSWY3DPEHPK3PXP" } as unknown as Record<string, unknown>)
    ).rejects.toThrow(/Security violation/i);
  });

  it("isolates background RPCs by sender.url and frameId and wipes staged credentials on lock", async () => {
    const { area, raw } = createMemoryStorage();
    const prefsStore = new NonSecretPrefsStore(area);
    const stateListeners = new Set<(s: SessionConnectionState) => void>();

    let state: SessionConnectionState = {
      connected: true,
      paired: true,
      pairingRequired: false,
      sessionId: "sid-1",
      sasCode: "654321",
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

    const client: AgentRpcClient = {
      connect: async () => state,
      disconnect: () => undefined,
      getState: () => state,
      syncStatus: async () => state,
      confirmPairingOnWire: async () => true,
      onStateChange: (cb) => {
        stateListeners.add(cb);
        return () => stateListeners.delete(cb);
      },
      call: async (req: AgentRequest): Promise<AgentResponse> => {
        if (req.op === "lock") {
          state = {
            ...state,
            agentStatus: { ...state.agentStatus!, unlocked: false, lastLockReason: "manual" }
          };
          for (const cb of stateListeners) cb(state);
          return { status: "ok" };
        }
        if (req.op === "searchItems") {
          return {
            status: "searchResults",
            items: [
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
            ]
          };
        }
        if (req.op === "getItem") {
          return {
            status: "item",
            vault: "v1",
            itemId: "gh-1",
            name: "GitHub",
            kind: "#Login",
            version: 1,
            fields: { username: "alice", password: "secret-password", url: "https://github.com" },
            evaluated: {},
            notes: null,
            tags: [],
            favorite: false,
            archived: false,
            needsRotation: false,
            urls: [{ url: "https://github.com", mode: "domain" }],
            sections: []
          };
        }
        if (req.op === "listVaults") {
          return {
            status: "vaults",
            vaults: [{ vault: "v1", name: "Personal", epoch: 1, role: "owner", itemCount: 1 }]
          };
        }
        return { status: "ok" };
      }
    };

    const router = new ExtensionBackgroundRouter({ client, prefsStore });

    // Content script CANNOT call popup-privileged operations
    await expect(
      router.handleMessage(
        { kind: "bg.searchItems", query: "" },
        { isExtensionPage: false, senderUrl: "https://evil.com", tabId: 1, frameId: 0 }
      )
    ).rejects.toThrow(/restricted/i);

    // Cross-origin iframe claiming parent origin is REJECTED
    const spoofedFrame = (await router.handleMessage(
      { kind: "bg.getFrameMatches", pageUrl: "https://github.com/login" },
      { isExtensionPage: false, senderUrl: "https://ads.evil.com/frame.html", tabId: 1, frameId: 4 }
    )) as { matches: unknown[]; error?: string };
    expect(spoofedFrame.matches).toEqual([]);
    expect(spoofedFrame.error).toMatch(/mismatch/i);

    // Subframe requesting getItemForFill for another origin is REJECTED
    await expect(
      router.handleMessage(
        {
          kind: "bg.getItemForFill",
          vault: "v1",
          itemId: "gh-1",
          pageUrl: "https://ads.evil.com/frame.html"
        },
        { isExtensionPage: false, senderUrl: "https://ads.evil.com/frame.html", tabId: 1, frameId: 4 }
      )
    ).rejects.toThrow(/not available to this origin/i);

    // Staged save in tab 1 frame 0 is invisible to tab 1 frame 2 AND wiped on lock
    await router.handleMessage(
      {
        kind: "bg.stageCredentialSave",
        pageUrl: "https://github.com/login",
        username: "alice",
        password: "pending-save-password"
      },
      { isExtensionPage: false, senderUrl: "https://github.com/login", tabId: 1, frameId: 0 }
    );
    expect(
      await router.handleMessage(
        { kind: "bg.getPendingSave", pageUrl: "https://github.com/login" },
        { isExtensionPage: false, senderUrl: "https://github.com/login", tabId: 1, frameId: 2 }
      )
    ).toBeNull();
    expect(
      await router.handleMessage(
        { kind: "bg.getPendingSave", pageUrl: "https://github.com/login" },
        { isExtensionPage: false, senderUrl: "https://github.com/login", tabId: 1, frameId: 0 }
      )
    ).not.toBeNull();

    // Ensure storage NEVER captured the staged password or SAS code
    expect(JSON.stringify(raw)).not.toContain("pending-save-password");
    expect(JSON.stringify(raw)).not.toContain("654321");

    // Lock wipes staged credential in memory
    await router.handleMessage({ kind: "bg.lock" }, { isExtensionPage: true });
    expect(
      await router.handleMessage(
        { kind: "bg.getPendingSave", pageUrl: "https://github.com/login" },
        { isExtensionPage: false, senderUrl: "https://github.com/login", tabId: 1, frameId: 0 }
      )
    ).toBeNull();
  });

  it("generates high-entropy CSPRNG passwords and passphrases", () => {
    const pw = generatePassword({ length: 24, uppercase: true, lowercase: true, digits: true, symbols: true });
    expect(pw.length).toBe(24);
    expect(/[A-Z]/.test(pw)).toBe(true);
    expect(/[a-z]/.test(pw)).toBe(true);
    expect(/[0-9]/.test(pw)).toBe(true);

    const phrase = generatePassphrase(5);
    expect(phrase.split("-")).toHaveLength(5);
  });

  it("builds valid Chrome and Firefox MV3 bundles with strict CSP and zero browser storage leaks", async () => {
    await buildAll();
    const extRoot = path.resolve(import.meta.dirname, "..");
    const chromeDir = path.join(extRoot, "dist/chrome");
    const firefoxDir = path.join(extRoot, "dist/firefox");

    const chromeManifest = JSON.parse(
      fs.readFileSync(path.join(chromeDir, "manifest.json"), "utf8")
    );
    const firefoxManifest = JSON.parse(
      fs.readFileSync(path.join(firefoxDir, "manifest.json"), "utf8")
    );

    expect(chromeManifest.manifest_version).toBe(3);
    expect(chromeManifest.background.service_worker).toBe("background.js");
    expect(chromeManifest.permissions).toEqual([
      "activeTab",
      "scripting",
      "nativeMessaging",
      "alarms",
      "storage"
    ]);
    expect(chromeManifest.content_security_policy.extension_pages).toContain("script-src 'self'");
    expect(chromeManifest.content_security_policy.extension_pages).toContain("object-src 'none'");

    // The manifest key pins the Chromium ID that dern-agent and the host
    // manifest template allow; Firefox has its own ID and no key.
    expect(chromeManifest.key).toBe(CHROMIUM_EXTENSION_KEY);
    const keyDigest = createHash("sha256")
      .update(Buffer.from(CHROMIUM_EXTENSION_KEY, "base64"))
      .digest("hex")
      .slice(0, 32);
    const derivedId = [...keyDigest].map((c) => "abcdefghijklmnop"[parseInt(c, 16)]).join("");
    expect(derivedId).toBe(CHROMIUM_EXTENSION_ID);
    const origin = `chrome-extension://${CHROMIUM_EXTENSION_ID}/`;
    expect(
      fs.readFileSync(path.join(extRoot, "../../crates/dern-agent/src/nmh.rs"), "utf8")
    ).toContain(`"${origin}"`);
    const hostTemplate = JSON.parse(
      fs.readFileSync(path.join(extRoot, "native-manifests/academy.rawkode.dern.chrome.json"), "utf8")
    );
    expect(hostTemplate.allowed_origins).toEqual([origin]);
    expect(firefoxManifest.key).toBeUndefined();

    expect(firefoxManifest.background.scripts).toEqual(["background.js"]);
    expect(firefoxManifest.browser_specific_settings.gecko.id).toBe("dern@rawkode.academy");

    // Verify zero Math.random() and zero localStorage/sessionStorage/indexedDB usage across ALL src files
    const srcRoot = path.join(extRoot, "src");
    const walkTsFiles = (dir: string): string[] => {
      const out: string[] = [];
      for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
        const full = path.join(dir, entry.name);
        if (entry.isDirectory()) {
          out.push(...walkTsFiles(full));
        } else if (entry.isFile() && entry.name.endsWith(".ts")) {
          out.push(full);
        }
      }
      return out;
    };
    const allSrcFiles = walkTsFiles(srcRoot);
    expect(allSrcFiles.length).toBeGreaterThanOrEqual(10);
    for (const fullPath of allSrcFiles) {
      const code = fs.readFileSync(fullPath, "utf8");
      expect(code, `forbidden web storage in ${fullPath}`).not.toMatch(
        /\blocalStorage\b|\bsessionStorage\b|\bindexedDB\b/
      );
      expect(code, `forbidden Math.random in ${fullPath}`).not.toMatch(/\bMath\.random\b/);
    }

    // Verify popup.html has zero inline scripts or styles
    const popupHtml = fs.readFileSync(path.join(chromeDir, "popup.html"), "utf8");
    expect(popupHtml).not.toMatch(/<script(?![^>]*\bsrc=)[^>]*>/i);
    expect(popupHtml).not.toMatch(/<style[\s>]/i);
    expect(popupHtml).not.toMatch(/\son[a-z]+\s*=/i);

    // The fill confirmation page is the only resource web pages may frame.
    const confirmationHtml = fs.readFileSync(path.join(chromeDir, "fillConfirm.html"), "utf8");
    expect(confirmationHtml).not.toMatch(/<script(?![^>]*\bsrc=)[^>]*>/i);
    expect(confirmationHtml).not.toMatch(/<style[\s>]/i);
    expect(confirmationHtml).not.toMatch(/\son[a-z]+\s*=/i);
    const builtManifest = JSON.parse(fs.readFileSync(path.join(chromeDir, "manifest.json"), "utf8"));
    expect(builtManifest.web_accessible_resources).toEqual([
      { resources: ["fillConfirm.html"], matches: ["https://*/*", "http://localhost/*"], use_dynamic_url: true }
    ]);
    const builtFirefox = JSON.parse(fs.readFileSync(path.join(chromeDir, "..", "firefox", "manifest.json"), "utf8"));
    // Firefox already serves extension resources at a per-install UUID origin.
    expect(builtFirefox.web_accessible_resources).toEqual([
      { resources: ["fillConfirm.html"], matches: ["https://*/*", "http://localhost/*"] }
    ]);

    for (const asset of [
      "background.js",
      "contentMain.js",
      "pageWebAuthn.js",
      "popup.js",
      "popup.html",
      "popup.css",
      "fillConfirm.js",
      "fillConfirm.html",
      "fillConfirm.css",
      "assets/icon-128.png"
    ]) {
      expect(fs.existsSync(path.join(chromeDir, asset))).toBe(true);
      expect(fs.existsSync(path.join(firefoxDir, asset))).toBe(true);
    }
  });
});
