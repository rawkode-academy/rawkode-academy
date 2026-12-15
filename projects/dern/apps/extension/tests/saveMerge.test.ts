import { describe, expect, it } from "vitest";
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
