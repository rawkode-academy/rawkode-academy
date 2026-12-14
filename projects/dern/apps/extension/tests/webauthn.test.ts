import { describe, expect, it, vi } from "vitest";
import { JSDOM } from "jsdom";
import { installMainWorldWebAuthnHook } from "../src/content/pageWebAuthn.js";
import { ClosedShadowUi } from "../src/content/shadowUi.js";
import { IsolatedWebAuthnBridge, type WebAuthnBackendClient } from "../src/content/webauthnBridge.js";

function setupWebAuthnDom(url = "https://github.com/settings/passkeys") {
  const dom = new JSDOM(`<!doctype html><html><body></body></html>`, { url });
  const win = dom.window as unknown as Window;
  const origCreate = vi.fn().mockResolvedValue({ id: "hw-cred-create", type: "public-key" });
  const origGet = vi.fn().mockResolvedValue({ id: "hw-cred-get", type: "public-key" });

  Object.defineProperty(win.navigator, "credentials", {
    configurable: true,
    value: {
      create: origCreate,
      get: origGet
    }
  });
  // The page is handling a click, as a real passkey registration would be.
  const userActivation = { isActive: true };
  Object.defineProperty(win.navigator, "userActivation", { configurable: true, value: userActivation });
  return { dom, win, origCreate, origGet, userActivation };
}

function stubCredentials(win: Window) {
  const origCreate = vi.fn().mockResolvedValue({ id: "native-create", type: "public-key" });
  const origGet = vi.fn().mockResolvedValue({ id: "native-get", type: "public-key" });
  Object.defineProperty(win.navigator, "credentials", {
    configurable: true,
    value: { create: origCreate, get: origGet }
  });
  Object.defineProperty(win.navigator, "userActivation", {
    configurable: true,
    value: { isActive: true }
  });
  return { origCreate, origGet };
}

const createOptions: CredentialCreationOptions = {
  publicKey: {
    rp: { id: "github.com", name: "GitHub" },
    user: { id: new Uint8Array([1]), name: "alice", displayName: "Alice" },
    challenge: new Uint8Array([1, 2, 3]),
    pubKeyCredParams: [{ type: "public-key", alg: -7 }]
  }
};
const getOptions: CredentialRequestOptions = {
  publicKey: { rpId: "github.com", challenge: new Uint8Array([4, 5, 6]) }
};

describe("WebAuthn Passkey Interception, exclude/allowCredentials & Hardware Fallback", () => {
  it("passes non-publicKey credential requests directly to original navigator.credentials", async () => {
    const { win, origCreate, origGet } = setupWebAuthnDom();
    installMainWorldWebAuthnHook(win);

    await win.navigator.credentials.create({ password: {} } as unknown as CredentialCreationOptions);
    await win.navigator.credentials.get({ mediation: "optional" } as CredentialRequestOptions);

    expect(origCreate).toHaveBeenCalledTimes(1);
    expect(origGet).toHaveBeenCalledTimes(1);
  });

  it("intercepts create(), enforces excludeCredentials, and returns compliant PublicKeyCredential", async () => {
    const { dom, win, origCreate } = setupWebAuthnDom();
    installMainWorldWebAuthnHook(win);

    const ui = new ClosedShadowUi(dom.window.document, win, { requireTrustedEvent: false });
    const backend: WebAuthnBackendClient = {
      lookupPasskeysForRp: vi.fn().mockResolvedValue({
        locked: false,
        options: [
          {
            vault: "v",
            itemId: "pk-existing",
            name: "github.com (alice)",
            rpId: "github.com",
            userName: "alice",
            credentialIdB64: "AQIDBA" // [1,2,3,4]
          }
        ]
      }),
      createPasskey: vi.fn().mockResolvedValue({
        vault: "v",
        itemId: "pk-new",
        credentialIdB64: "BQYHCA",
        rpId: "github.com",
        attestationObjectB64: "o2NmbXRkbm9uZWdhdHRTdG10oGhhdXRoRGF0YUg",
        clientDataJsonB64: "eyJ0eXBlIjoid2ViYXV0aG4uY3JlYXRlIn0",
        authenticatorDataB64: "dGVzdC1hdXRoLWRhdGE",
        publicKeySpkiB64: "MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAE",
        alg: -7
      }),
      getPasskeyAssertion: vi.fn()
    };

    const bridge = new IsolatedWebAuthnBridge(win, ui, backend);
    bridge.start();

    // 1. excludeCredentials match rejects with InvalidStateError, but only after
    // the user has approved the sheet: nothing is revealed before consent.
    const excludedPromise = win.navigator.credentials.create({
        publicKey: {
          rp: { id: "github.com", name: "GitHub" },
          user: {
            id: new Uint8Array([1, 2]),
            name: "alice",
            displayName: "Alice"
          },
          challenge: new Uint8Array([9, 9, 9]),
          pubKeyCredParams: [{ type: "public-key", alg: -7 }],
          excludeCredentials: [{ type: "public-key", id: new Uint8Array([1, 2, 3, 4]) }]
        }
      });
    let excludedSettled = false;
    excludedPromise.then(
      () => {
        excludedSettled = true;
      },
      () => {
        excludedSettled = true;
      }
    );
    await new Promise((r) => setTimeout(r, 15));
    expect(excludedSettled).toBe(false);
    const excludedSheet = ui._getInternalShadowsForTest().passkey!;
    (excludedSheet.querySelector('[data-action="dern-passkey-create"]') as HTMLButtonElement).click();
    await expect(excludedPromise).rejects.toThrow(/excludeCredentials/i);
    expect(backend.createPasskey).not.toHaveBeenCalled();

    // 2. Valid create() opens closed Shadow DOM sheet -> user clicks Save Passkey (UV=1)
    const createPromise = win.navigator.credentials.create({
      publicKey: {
        rp: { id: "github.com", name: "GitHub" },
        user: {
          id: new Uint8Array([1, 2]),
          name: "alice",
          displayName: "Alice"
        },
        challenge: new Uint8Array([9, 9, 9]),
        pubKeyCredParams: [{ type: "public-key", alg: -7 }]
      }
    });

    await new Promise((r) => setTimeout(r, 15));
    const shadow = ui._getInternalShadowsForTest().passkey!;
    const approveBtn = shadow.querySelector('[data-action="dern-passkey-create"]') as HTMLButtonElement;
    approveBtn.click();

    const cred = (await createPromise) as PublicKeyCredential & {
      toJSON: () => Record<string, unknown>;
    };
    expect(origCreate).not.toHaveBeenCalled();
    expect(cred.id).toBe("BQYHCA");
    expect(cred.type).toBe("public-key");
    expect(cred.authenticatorAttachment).toBe("platform");
    const attResp = cred.response as AuthenticatorAttestationResponse;
    expect(attResp.getTransports()).toEqual(["internal", "hybrid"]);
    expect(attResp.getPublicKeyAlgorithm()).toBe(-7);
    expect(attResp.attestationObject.byteLength).toBeGreaterThan(0);
    expect(cred.toJSON()).toHaveProperty("response.attestationObject", "o2NmbXRkbm9uZWdhdHRTdG10oGhhdXRoRGF0YUg");
  });

  it("intercepts get(), honors allowCredentials, and supports clean hardware/device passkey fallback", async () => {
    const { dom, win, origGet } = setupWebAuthnDom();
    installMainWorldWebAuthnHook(win);

    const ui = new ClosedShadowUi(dom.window.document, win, { requireTrustedEvent: false });
    const backend: WebAuthnBackendClient = {
      lookupPasskeysForRp: vi.fn().mockResolvedValue({
        locked: false,
        options: [
          {
            vault: "v",
            itemId: "pk-1",
            name: "GitHub (alice)",
            rpId: "github.com",
            userName: "alice",
            credentialIdB64: "BQYHCA"
          }
        ]
      }),
      createPasskey: vi.fn(),
      getPasskeyAssertion: vi.fn().mockResolvedValue({
        vault: "v",
        itemId: "pk-1",
        credentialIdB64: "BQYHCA",
        userHandleB64: "AQID",
        authenticatorDataB64: "YXV0aC1kYXRh",
        clientDataJsonB64: "eyJ0eXBlIjoid2ViYXV0aG4uZ2V0In0",
        signatureB64: "c2lnbmF0dXJl",
        signCount: 2
      })
    };

    const bridge = new IsolatedWebAuthnBridge(win, ui, backend);
    bridge.start();

    // 1. User selects Dern passkey
    const getPromise = win.navigator.credentials.get({
      publicKey: {
        rpId: "github.com",
        challenge: new Uint8Array([7, 7, 7]),
        allowCredentials: [{ type: "public-key", id: new Uint8Array([5, 6, 7, 8]) }]
      }
    });
    await new Promise((r) => setTimeout(r, 15));
    const shadow = ui._getInternalShadowsForTest().passkey!;
    const pkBtn = shadow.querySelector('[data-passkey-id="BQYHCA"]') as HTMLButtonElement;
    pkBtn.click();

    const assertion = (await getPromise) as PublicKeyCredential;
    expect(assertion.id).toBe("BQYHCA");
    const assertResp = assertion.response as AuthenticatorAssertionResponse;
    expect(assertResp.signature.byteLength).toBeGreaterThan(0);
    expect(assertResp.userHandle?.byteLength).toBe(3);
    expect(origGet).not.toHaveBeenCalled();

    // 2. User clicks "Use hardware / device passkey" -> cleanly delegates to origGet
    const fallbackPromise = win.navigator.credentials.get({
      publicKey: {
        rpId: "github.com",
        challenge: new Uint8Array([8, 8, 8])
      }
    });
    await new Promise((r) => setTimeout(r, 15));
    const hwShadow = ui._getInternalShadowsForTest().passkey!;
    const hwBtn = hwShadow.querySelector('[data-action="hardware-passkey-fallback"]') as HTMLButtonElement;
    hwBtn.click();

    const hwCred = await fallbackPromise;
    expect(origGet).toHaveBeenCalledTimes(1);
    expect(hwCred).toEqual({ id: "hw-cred-get", type: "public-key" });
  });

  it("answers a create() with an excluded credential like any other once the user cancels", async () => {
    const { dom, win } = setupWebAuthnDom();
    installMainWorldWebAuthnHook(win);
    const ui = new ClosedShadowUi(dom.window.document, win, { requireTrustedEvent: false });
    const backend: WebAuthnBackendClient = {
      lookupPasskeysForRp: vi.fn().mockResolvedValue({
        locked: false,
        options: [
          {
            vault: "v",
            itemId: "pk-existing",
            name: "github.com (alice)",
            rpId: "github.com",
            userName: "alice",
            credentialIdB64: "AQIDBA"
          }
        ]
      }),
      createPasskey: vi.fn(),
      getPasskeyAssertion: vi.fn()
    };
    new IsolatedWebAuthnBridge(win, ui, backend).start();

    const create = (excluded: Uint8Array<ArrayBuffer>) =>
      win.navigator.credentials.create({
        publicKey: {
          rp: { id: "github.com", name: "GitHub" },
          user: { id: new Uint8Array([1]), name: "alice", displayName: "Alice" },
          challenge: new Uint8Array([1, 2, 3]),
          pubKeyCredParams: [{ type: "public-key", alg: -7 }],
          excludeCredentials: [{ type: "public-key", id: excluded }]
        }
      });
    const cancel = async (pending: Promise<unknown>) => {
      await new Promise((r) => setTimeout(r, 15));
      const sheet = ui._getInternalShadowsForTest().passkey!;
      (sheet.querySelector(".dern-btn-ghost") as HTMLButtonElement).click();
      return pending.then(
        () => "resolved",
        (err: Error) => `${err.name}: ${err.message}`
      );
    };

    const held = await cancel(create(new Uint8Array([1, 2, 3, 4])));
    const notHeld = await cancel(create(new Uint8Array([9, 9, 9, 9])));
    expect(held).toMatch(/^NotAllowedError/);
    expect(held).toBe(notHeld);
  });

  it("lets a top-level create() without user activation reach Dern, as browsers allow", async () => {
    const { win, origCreate, userActivation } = setupWebAuthnDom();
    userActivation.isActive = false;
    installMainWorldWebAuthnHook(win);
    const requests: unknown[] = [];
    win.addEventListener("__dern_webauthn_req_v1__", (ev) => requests.push((ev as CustomEvent).detail));

    const abort = new AbortController();
    const pending = win.navigator.credentials.create({ ...createOptions, signal: abort.signal });
    await new Promise((r) => setTimeout(r, 5));
    expect(requests).toHaveLength(1);
    expect(origCreate).not.toHaveBeenCalled();
    abort.abort();
    await expect(pending).rejects.toThrow(/aborted/i);
  });

  it("leaves a nested frame's create() without user activation to the browser, in the hook and in the bridge", async () => {
    const dom = new JSDOM(`<!doctype html><html><body><iframe id="pay"></iframe></body></html>`, {
      url: "https://github.com/"
    });
    const frameWindow = (dom.window.document.getElementById("pay") as HTMLIFrameElement)
      .contentWindow as unknown as Window;
    const { origCreate } = stubCredentials(frameWindow);
    Object.defineProperty(frameWindow.navigator, "userActivation", {
      configurable: true,
      value: { isActive: false }
    });
    Object.defineProperty(frameWindow.document, "featurePolicy", {
      configurable: true,
      value: { allowsFeature: () => true }
    });
    class FakeIntersectionObserver {}
    class FakeIntersectionObserverEntry {}
    Object.defineProperty(FakeIntersectionObserverEntry.prototype, "isVisible", { value: false });
    Object.assign(frameWindow, {
      IntersectionObserver: FakeIntersectionObserver,
      IntersectionObserverEntry: FakeIntersectionObserverEntry
    });
    installMainWorldWebAuthnHook(frameWindow);
    const requests: unknown[] = [];
    frameWindow.addEventListener("__dern_webauthn_req_v1__", (ev) => requests.push((ev as CustomEvent).detail));

    const cred = await frameWindow.navigator.credentials.create(createOptions);
    expect(cred).toEqual({ id: "native-create", type: "public-key" });
    expect(origCreate).toHaveBeenCalledTimes(1);
    expect(requests).toHaveLength(0);

    // A page that dispatches the bridge event itself gets the same answer.
    const ui = new ClosedShadowUi(frameWindow.document, frameWindow, { requireTrustedEvent: false });
    const backend: WebAuthnBackendClient = {
      lookupPasskeysForRp: vi.fn().mockResolvedValue({ locked: false, options: [] }),
      createPasskey: vi.fn(),
      getPasskeyAssertion: vi.fn()
    };
    const bridge = new IsolatedWebAuthnBridge(frameWindow, ui, backend);
    const replies: unknown[] = [];
    frameWindow.addEventListener("__dern_webauthn_res_v1__:forged", (ev) => replies.push((ev as CustomEvent).detail));
    await bridge.handleBridgeRequest({
      requestId: "forged",
      op: "create",
      rpId: "github.com",
      userName: "alice",
      challengeB64: "AQID",
      pubKeyCredParams: [-7]
    });
    expect(replies).toEqual([{ action: "fallback" }]);
    expect(backend.lookupPasskeysForRp).not.toHaveBeenCalled();
    expect(ui._getInternalShadowsForTest().passkey).toBeNull();
  });

  it("leaves WebAuthn in nested frames to the browser unless the embedder delegated it", async () => {
    const dom = new JSDOM(`<!doctype html><html><body><iframe id="ad"></iframe></body></html>`, {
      url: "https://github.com/"
    });
    const frameWindow = (dom.window.document.getElementById("ad") as HTMLIFrameElement)
      .contentWindow as unknown as Window;
    expect(frameWindow.top).not.toBe(frameWindow);
    const { origCreate, origGet } = stubCredentials(frameWindow);
    installMainWorldWebAuthnHook(frameWindow);
    const requests: unknown[] = [];
    frameWindow.addEventListener("__dern_webauthn_req_v1__", (ev) => requests.push(ev));

    await frameWindow.navigator.credentials.create(createOptions);
    await frameWindow.navigator.credentials.get(getOptions);
    expect(origCreate).toHaveBeenCalledTimes(1);
    expect(origGet).toHaveBeenCalledTimes(1);
    expect(requests).toHaveLength(0);

    // With publickey-credentials-get delegated to the frame, get() reaches Dern,
    // but only where the browser can report whether Dern's sheet is visible.
    Object.defineProperty(frameWindow.document, "featurePolicy", {
      configurable: true,
      value: { allowsFeature: (feature: string) => feature === "publickey-credentials-get" }
    });
    await frameWindow.navigator.credentials.get(getOptions);
    expect(origGet).toHaveBeenCalledTimes(2);
    expect(requests).toHaveLength(0);

    class FakeIntersectionObserver {}
    class FakeIntersectionObserverEntry {}
    Object.defineProperty(FakeIntersectionObserverEntry.prototype, "isVisible", { value: false });
    Object.assign(frameWindow, {
      IntersectionObserver: FakeIntersectionObserver,
      IntersectionObserverEntry: FakeIntersectionObserverEntry
    });
    const abort = new AbortController();
    const pending = frameWindow.navigator.credentials.get({ ...getOptions, signal: abort.signal });
    await new Promise((r) => setTimeout(r, 5));
    expect(requests).toHaveLength(1);
    // Create is still not delegated.
    await frameWindow.navigator.credentials.create(createOptions);
    expect(origCreate).toHaveBeenCalledTimes(2);
    expect(requests).toHaveLength(1);
    abort.abort();
    await expect(pending).rejects.toThrow(/aborted/i);
  });

  it("shows the passkey sign-in sheet at one fixed size whether or not Dern holds a credential", () => {
    const dom = new JSDOM(`<!doctype html><html><body></body></html>`, { url: "https://github.com/login" });
    const doc = dom.window.document;
    const ui = new ClosedShadowUi(doc, dom.window as unknown as Window, { requireTrustedEvent: false });
    const option = {
      credentialIdB64: "AQID",
      itemId: "gh",
      vault: "v1",
      name: "GitHub",
      userName: "alice",
      rpId: "github.com"
    };
    const states = [
      { options: [], locked: false },
      { options: [], locked: true },
      { options: [option], locked: false },
      { options: [option, { ...option, credentialIdB64: "BAUG", userName: "bob" }], locked: false }
    ];
    const outlines = states.map((state) => {
      ui.showPasskeyGetSheet({
        rpId: "github.com",
        origin: "https://github.com",
        options: state.options as never,
        locked: state.locked,
        onSelectPasskey: vi.fn(),
        onHardwareFallback: vi.fn(),
        onCancel: vi.fn()
      });
      // What the page can see: the host element, and the card's outline
      // through hit testing.
      const host = doc.querySelector("dern-ui-portal[data-dern-passkey]")!;
      const shadow = ui._getInternalShadowsForTest().passkey!;
      const card = shadow.querySelector(".dern-card")!;
      const css = shadow.querySelector("style")!.textContent ?? "";
      expect(css).toMatch(/\.dern-passkey-get\s*\{[^}]*height:\s*min\(280px/);
      return { host: host.outerHTML, cardClass: card.className };
    });
    for (const outline of outlines) {
      expect(outline).toEqual(outlines[0]);
    }
    expect(outlines[0]!.cardClass).toContain("dern-passkey-get");
    ui.destroyAll();
  });
});
