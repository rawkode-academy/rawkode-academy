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
  return { dom, win, origCreate, origGet };
}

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

    // 1. excludeCredentials match must reject with InvalidStateError
    await expect(
      win.navigator.credentials.create({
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
      })
    ).rejects.toThrow(/excludeCredentials/i);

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
});
