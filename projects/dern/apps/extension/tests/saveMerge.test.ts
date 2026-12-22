import { describe, expect, it } from "vitest";
import { ExtensionBackgroundRouter, type AgentRpcClient } from "../src/background/router.js";
import { NonSecretPrefsStore } from "../src/shared/prefs.js";
import { AgentProtocolError, type AgentRequest, type PutItemPayload } from "../src/shared/protocol.js";
import type { ItemDetail } from "../src/shared/protocol.js";
import { buildPutPayloadForSave, findMatchingExistingLogin } from "../src/shared/saveMerge.js";

function sampleExistingLogin(): ItemDetail {
  return {
    vault: "at:space/did:plc:alice/academy.rawkode.dern.vault/personal",
    itemId: "item-123",
    name: "GitHub (alice)",
    kind: "#Login",
    version: 4,
    fields: {
      username: "alice",
      password: "old-password",
      url: "https://github.com/login",
      totp: "JBSWY3DPEHPK3PXP",
      customCueField: "keep-me"
    },
    evaluated: {},
    notes: "Primary developer account\nRecovery hint kept here",
    tags: ["work", "critical"],
    favorite: true,
    archived: false,
    needsRotation: false,
    urls: [
      { url: "https://github.com/login", mode: "domain", label: "Main" },
      { url: "https://docs.github.com", mode: "never", label: "Docs ignored" }
    ],
    sections: [
      {
        title: "Passkey",
        fields: [
          { label: "rpId", value: "github.com", kind: "text" },
          { label: "userName", value: "alice", kind: "text" },
          { label: "credentialId", value: "cred-id-b64", kind: "text" },
          { label: "privateKey", value: "pkcs8-priv-b64", kind: "concealed" }
        ]
      },
      {
        title: "Recovery",
        fields: [{ label: "Backup 2FA", value: "SECRET-TOTP", kind: "totp" }]
      }
    ]
  };
}

describe("Non-Destructive Save / Update Merge", () => {
  it("merges new password & URL into existing item without wiping totp, notes, tags, sections, or URL bindings", () => {
    const existing = sampleExistingLogin();
    const payload = buildPutPayloadForSave({
      existing,
      capture: {
        origin: "https://gist.github.com",
        url: "https://gist.github.com/auth",
        username: "alice",
        password: "brand-new-rotated-password"
      }
    });

    expect(payload.name).toBe("GitHub (alice)");
    expect(payload.kind).toBe("#Login");
    expect(payload.fields.username).toBe("alice");
    expect(payload.fields.password).toBe("brand-new-rotated-password");
    expect(payload.fields.totp).toBe("JBSWY3DPEHPK3PXP");
    expect(payload.fields.customCueField).toBe("keep-me");
    expect(payload.fields.url).toBe("https://github.com/login");
    expect(payload.notes).toBe("Primary developer account\nRecovery hint kept here");
    expect(payload.tags).toEqual(["work", "critical"]);
    expect(payload.favorite).toBe(true);
    expect(payload.archived).toBe(false);
    expect(payload.sections).toHaveLength(2);
    expect(payload.sections![0]!.title).toBe("Passkey");
    expect(payload.sections![1]!.fields[0]!.value).toBe("SECRET-TOTP");
    // github.com (domain) already covers gist.github.com, and the `never` binding is preserved
    expect(payload.urls).toHaveLength(2);
    expect(payload.urls![1]!.mode).toBe("never");
  });

  it("appends new URL binding when existing item only has Exact or Never bindings for another URL", () => {
    const existing = sampleExistingLogin();
    existing.urls = [{ url: "https://docs.github.com", mode: "never" }];
    const payload = buildPutPayloadForSave({
      existing,
      capture: {
        origin: "https://gist.github.com",
        url: "https://gist.github.com/login",
        username: "",
        password: "pw-only-change"
      }
    });
    // Preserves username when password-change form omits username input
    expect(payload.fields.username).toBe("alice");
    expect(payload.fields.password).toBe("pw-only-change");
    expect(payload.urls).toEqual([
      { url: "https://docs.github.com", mode: "never" },
      { url: "https://gist.github.com", mode: "domain" }
    ]);
  });

  it("distinguishes separate accounts on the same origin and creates clean new #Login payloads", () => {
    const existing = sampleExistingLogin();
    expect(findMatchingExistingLogin([existing], "https://github.com", "alice")?.itemId).toBe(
      "item-123"
    );
    expect(findMatchingExistingLogin([existing], "https://github.com", "bob")).toBeNull();

    const created = buildPutPayloadForSave({
      existing: null,
      capture: {
        origin: "https://github.com",
        url: "https://github.com/signup",
        username: "bob",
        password: "bob-password"
      }
    });
    expect(created.name).toBe("github.com (bob)");
    expect(created.kind).toBe("#Login");
    expect(created.fields).toEqual({
      username: "bob",
      password: "bob-password",
      url: "https://github.com/signup"
    });
    expect(created.urls).toEqual([{ url: "https://github.com", mode: "domain" }]);
  });

  it("does not let a username the page set choose between several logins for the site", () => {
    const alice = sampleExistingLogin();
    const bob = { ...sampleExistingLogin(), itemId: "item-bob", fields: { ...alice.fields, username: "bob" } };
    expect(findMatchingExistingLogin([alice, bob], "https://github.com", "bob")?.itemId).toBe("item-bob");
    expect(findMatchingExistingLogin([alice, bob], "https://github.com", "bob", false)).toBeNull();
    // With one login for the site there is no choice to make.
    expect(findMatchingExistingLogin([alice], "https://github.com", "alice", false)?.itemId).toBe("item-123");
  });
});

describe("Saving a captured login", () => {
  const frame = { isExtensionPage: false, senderUrl: "https://github.com/login", tabId: 1, frameId: 0 };
  const pageUrl = "https://github.com/login";

  function saveRouter(stored: ItemDetail[], staleReads = 0) {
    const saved: PutItemPayload[] = [];
    const state = { connected: true, paired: true, pairingRequired: false, agentStatus: { unlocked: true } };
    const client = {
      connect: async () => state,
      disconnect: () => undefined,
      getState: () => state,
      syncStatus: async () => state,
      confirmPairingOnWire: async () => true,
      onStateChange: () => () => undefined,
      call: async (req: AgentRequest) => {
        switch (req.op) {
          case "listVaults":
            return { status: "vaults", vaults: [{ vault: "v1", name: "Personal", role: "owner" }] };
          case "searchItems":
            return {
              status: "searchResults",
              items: stored
                .filter((item) => req.include_archived || !item.archived)
                .map((item) => ({ ...item, urls: item.urls.map((u) => u.url), trashed: false }))
            };
          case "getItem": {
            const item = stored.find((i) => i.itemId === req.name_or_id)!;
            return { status: "item", ...item, version: staleReads > 0 ? item.version - 1 : item.version };
          }
          case "putItem": {
            const current = stored.find((i) => i.itemId === req.item.replaces?.itemId);
            if (current && current.version !== req.item.replaces!.version) {
              staleReads -= 1;
              throw new AgentProtocolError("conflict", "changed since it was opened");
            }
            saved.push(req.item);
            return { status: "itemSaved", vault: req.vault, item_id: "saved", version: 1 };
          }
          default:
            throw new Error(`unexpected ${req.op}`);
        }
      }
    } as unknown as AgentRpcClient;
    const storage = { get: async () => ({}), set: async () => undefined, remove: async () => undefined };
    return { saved, router: new ExtensionBackgroundRouter({ client, prefsStore: new NonSecretPrefsStore(storage) }) };
  }

  async function save(router: ExtensionBackgroundRouter, mode: "create" | "update", customName?: string) {
    await router.handleMessage(
      { kind: "bg.stageCredentialSave", pageUrl, username: "alice", password: "new-pw", usernameFromUser: true },
      frame
    );
    return router.handleMessage({ kind: "bg.commitPendingSave", pageUrl, targetVault: "v1", mode, customName }, frame);
  }

  it("gives a new login a name no other item has, archived ones included", async () => {
    const existing = { ...sampleExistingLogin(), vault: "v1", name: "github.com (alice)" };
    const archived = { ...existing, itemId: "old", name: "github.com (alice) (2)", archived: true };
    const { router, saved } = saveRouter([existing, archived]);
    await save(router, "create");
    await save(router, "create", "github.com (alice)");
    expect(saved.map((item) => [item.name, item.replaces])).toEqual([
      ["github.com (alice) (3)", undefined],
      ["github.com (alice) (3)", undefined]
    ]);
  });

  it("updates the item it read, and reads it again once if it changed meanwhile", async () => {
    const existing = { ...sampleExistingLogin(), vault: "v1", version: 5 };
    const { router, saved } = saveRouter([existing], 1);
    await save(router, "update");
    expect(saved).toHaveLength(1);
    expect(saved[0]!.replaces).toEqual({ itemId: existing.itemId, version: 5 });
    expect(saved[0]!.fields.password).toBe("new-pw");

    const { router: busy } = saveRouter([existing], 5);
    await expect(save(busy, "update")).rejects.toThrow(/changed/);
  });
});
