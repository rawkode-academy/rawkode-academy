/**
 * `MAIN`-world WebAuthn interceptor injected at `document_start`.
 *
 * Captures the native `navigator.credentials.create` and `navigator.credentials.get`
 * implementations in a private closure before page scripts run. For `publicKey`
 * requests, bridges safely over non-privileged `CustomEvent`s to the isolated
 * content script -> service worker -> `dern-nmh` -> `dern-agent`, and delegates
 * cleanly to the original browser methods when the user selects hardware/device
 * passkey fallback or when non-`publicKey` credentials are requested.
 */

import { browserReportsVisibility } from "./presentation.js";

export const WEBAUTHN_REQ_EVENT = "__dern_webauthn_req_v1__";
export const WEBAUTHN_RES_PREFIX = "__dern_webauthn_res_v1__:";

function b64UrlEncode(bytes: Uint8Array): string {
  let binary = "";
  for (let i = 0; i < bytes.length; i += 1) {
    binary += String.fromCharCode(bytes[i]!);
  }
  return btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/g, "");
}

function b64UrlDecode(b64url: string): ArrayBuffer {
  const clean = b64url.trim().replace(/-/g, "+").replace(/_/g, "/");
  const pad = (4 - (clean.length % 4)) % 4;
  const bin = atob(clean + "=".repeat(pad));
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i += 1) {
    out[i] = bin.charCodeAt(i);
  }
  return out.buffer;
}

function toUint8Array(buf: BufferSource): Uint8Array {
  if (buf instanceof ArrayBuffer) return new Uint8Array(buf);
  if (ArrayBuffer.isView(buf)) return new Uint8Array(buf.buffer, buf.byteOffset, buf.byteLength);
  throw new TypeError("Expected BufferSource");
}

function randomRequestId(): string {
  const bytes = new Uint8Array(16);
  globalThis.crypto.getRandomValues(bytes);
  return Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
}

export interface WebAuthnBridgeRequestPayload {
  requestId: string;
  op: "create" | "get";
  rpId: string;
  rpName?: string;
  userName?: string;
  userDisplayName?: string;
  userHandleB64?: string;
  challengeB64: string;
  pubKeyCredParams?: number[];
  excludeCredentials?: string[];
  allowCredentials?: string[];
}

export type WebAuthnBridgeResponsePayload =
  | { action: "fallback" }
  | { action: "error"; name: string; message: string }
  | {
      action: "created";
      credentialIdB64: string;
      attestationObjectB64: string;
      clientDataJsonB64: string;
      authenticatorDataB64: string;
      publicKeySpkiB64: string;
      alg: number;
    }
  | {
      action: "assertion";
      credentialIdB64: string;
      userHandleB64: string;
      authenticatorDataB64: string;
      clientDataJsonB64: string;
      signatureB64: string;
    };

interface PermissionsPolicyLike {
  allowsFeature(feature: string): boolean;
}

function isTopLevelFrame(win: Window): boolean {
  try {
    return win.top === win;
  } catch {
    return false;
  }
}

/**
 * Whether Dern may answer this WebAuthn call itself, in place of the browser.
 *
 * The native API refuses calls from nested frames that their embedder has not
 * delegated `publickey-credentials-get` / `publickey-credentials-create` to,
 * and refuses a nested frame's `create()` without transient user activation.
 * Dern's hook replaces the native API, so it must apply the same rules: when
 * they are not met, the call goes to the browser, which enforces them. Fails
 * closed (to the browser) when the frame's policy or activation cannot be read.
 * A top-level `create()` needs no activation (a page may register a passkey
 * after an await, or upgrade a password sign-in to a passkey); Dern's sheet
 * still waits for the user's click.
 *
 * In a nested frame Dern's sheet also needs the browser to report whether it is
 * visible: the frame cannot see an embedder that makes it transparent or covers
 * it, and the browser's own passkey UI cannot be hidden that way. Where the
 * browser gives no such report, nested frames are left to the browser.
 */
export function dernMayHandleWebAuthn(win: Window, op: "create" | "get"): boolean {
  if (!isTopLevelFrame(win)) {
    const doc = win.document as Document & {
      permissionsPolicy?: PermissionsPolicyLike;
      featurePolicy?: PermissionsPolicyLike;
    };
    const policy = doc?.permissionsPolicy ?? doc?.featurePolicy;
    const feature = op === "create" ? "publickey-credentials-create" : "publickey-credentials-get";
    let delegated = false;
    try {
      delegated = typeof policy?.allowsFeature === "function" && policy.allowsFeature(feature) === true;
    } catch {
      delegated = false;
    }
    if (!delegated) return false;
    if (!browserReportsVisibility(win)) return false;
    if (op === "create") {
      const activation = (win.navigator as Navigator & { userActivation?: { isActive?: boolean } })
        .userActivation;
      if (activation?.isActive !== true) return false;
    }
  }
  return true;
}

function buildRegistrationCredential(
  res: Extract<WebAuthnBridgeResponsePayload, { action: "created" }>
): PublicKeyCredential {
  const rawId = b64UrlDecode(res.credentialIdB64);
  const clientDataJSON = b64UrlDecode(res.clientDataJsonB64);
  const attestationObject = b64UrlDecode(res.attestationObjectB64);
  const authenticatorData = b64UrlDecode(res.authenticatorDataB64);
  const publicKeySpki = b64UrlDecode(res.publicKeySpkiB64);
  const transports = ["internal", "hybrid"];

  const response: AuthenticatorAttestationResponse = {
    clientDataJSON,
    attestationObject,
    getTransports: () => [...transports],
    getAuthenticatorData: () => authenticatorData,
    getPublicKey: () => publicKeySpki,
    getPublicKeyAlgorithm: () => res.alg
  } as unknown as AuthenticatorAttestationResponse;

  return {
    id: res.credentialIdB64,
    rawId,
    type: "public-key",
    authenticatorAttachment: "platform",
    response,
    getClientExtensionResults: () => ({}),
    toJSON: () => ({
      id: res.credentialIdB64,
      rawId: res.credentialIdB64,
      type: "public-key",
      authenticatorAttachment: "platform",
      clientExtensionResults: {},
      response: {
        clientDataJSON: res.clientDataJsonB64,
        attestationObject: res.attestationObjectB64,
        transports: [...transports],
        authenticatorData: res.authenticatorDataB64,
        publicKey: res.publicKeySpkiB64,
        publicKeyAlgorithm: res.alg
      }
    })
  } as unknown as PublicKeyCredential;
}

function buildAssertionCredential(
  res: Extract<WebAuthnBridgeResponsePayload, { action: "assertion" }>
): PublicKeyCredential {
  const rawId = b64UrlDecode(res.credentialIdB64);
  const clientDataJSON = b64UrlDecode(res.clientDataJsonB64);
  const authenticatorData = b64UrlDecode(res.authenticatorDataB64);
  const signature = b64UrlDecode(res.signatureB64);
  const userHandle = res.userHandleB64 ? b64UrlDecode(res.userHandleB64) : null;

  const response: AuthenticatorAssertionResponse = {
    clientDataJSON,
    authenticatorData,
    signature,
    userHandle
  } as unknown as AuthenticatorAssertionResponse;

  return {
    id: res.credentialIdB64,
    rawId,
    type: "public-key",
    authenticatorAttachment: "platform",
    response,
    getClientExtensionResults: () => ({}),
    toJSON: () => ({
      id: res.credentialIdB64,
      rawId: res.credentialIdB64,
      type: "public-key",
      authenticatorAttachment: "platform",
      clientExtensionResults: {},
      response: {
        clientDataJSON: res.clientDataJsonB64,
        authenticatorData: res.authenticatorDataB64,
        signature: res.signatureB64,
        userHandle: res.userHandleB64 || undefined
      }
    })
  } as unknown as PublicKeyCredential;
}

export function installMainWorldWebAuthnHook(win: Window): { uninstall: () => void } | null {
  const creds = win.navigator?.credentials;
  if (!creds || typeof creds.create !== "function" || typeof creds.get !== "function") {
    return null;
  }

  // Guard against double installation
  const marker = "__dernWebAuthnInstalled";
  if ((creds as unknown as Record<string, unknown>)[marker]) {
    return null;
  }

  const origCreate = creds.create.bind(creds);
  const origGet = creds.get.bind(creds);
  const CustomEvt = (win as unknown as { CustomEvent?: typeof CustomEvent }).CustomEvent ?? CustomEvent;
  const DomExc = (win as unknown as { DOMException?: typeof DOMException }).DOMException ?? DOMException;

  const dispatchToBridge = (
    payload: WebAuthnBridgeRequestPayload,
    signal?: AbortSignal
  ): Promise<WebAuthnBridgeResponsePayload> => {
    return new Promise((resolve, reject) => {
      if (signal?.aborted) {
        reject(new DomExc("The operation was aborted.", "AbortError"));
        return;
      }

      const resEventName = `${WEBAUTHN_RES_PREFIX}${payload.requestId}`;
      const onReply = (ev: Event) => {
        cleanup();
        const detail = (ev as CustomEvent<WebAuthnBridgeResponsePayload>).detail;
        resolve(detail ?? { action: "fallback" });
      };
      const onAbort = () => {
        cleanup();
        reject(new DomExc("The operation was aborted.", "AbortError"));
      };
      const timer = setTimeout(() => {
        cleanup();
        resolve({ action: "fallback" });
      }, 120_000);

      const cleanup = () => {
        clearTimeout(timer);
        win.removeEventListener(resEventName, onReply);
        signal?.removeEventListener("abort", onAbort);
      };

      win.addEventListener(resEventName, onReply, { once: true });
      signal?.addEventListener("abort", onAbort, { once: true });
      win.dispatchEvent(new CustomEvt(WEBAUTHN_REQ_EVENT, { detail: payload }));
    });
  };

  const hookedCreate = async (options?: CredentialCreationOptions): Promise<Credential | null> => {
    if (!options?.publicKey || !dernMayHandleWebAuthn(win, "create")) {
      return origCreate(options);
    }
    const pk = options.publicKey;
    const rpId = pk.rp?.id || win.location.hostname;
    const payload: WebAuthnBridgeRequestPayload = {
      requestId: randomRequestId(),
      op: "create",
      rpId,
      rpName: pk.rp?.name,
      userName: pk.user?.name ?? "",
      userDisplayName: pk.user?.displayName,
      userHandleB64: pk.user?.id ? b64UrlEncode(toUint8Array(pk.user.id)) : "",
      challengeB64: b64UrlEncode(toUint8Array(pk.challenge)),
      pubKeyCredParams: (pk.pubKeyCredParams ?? []).map((p) => p.alg),
      excludeCredentials: (pk.excludeCredentials ?? []).map((c) => b64UrlEncode(toUint8Array(c.id)))
    };

    const reply = await dispatchToBridge(payload, options.signal);
    if (reply.action === "fallback") {
      return origCreate(options);
    }
    if (reply.action === "error") {
      throw new DomExc(reply.message, reply.name);
    }
    if (reply.action === "created") {
      return buildRegistrationCredential(reply);
    }
    return origCreate(options);
  };

  const hookedGet = async (options?: CredentialRequestOptions): Promise<Credential | null> => {
    if (!options?.publicKey || !dernMayHandleWebAuthn(win, "get")) {
      return origGet(options);
    }
    const pk = options.publicKey;
    const rpId = pk.rpId || win.location.hostname;
    const payload: WebAuthnBridgeRequestPayload = {
      requestId: randomRequestId(),
      op: "get",
      rpId,
      challengeB64: b64UrlEncode(toUint8Array(pk.challenge)),
      allowCredentials: (pk.allowCredentials ?? []).map((c) => b64UrlEncode(toUint8Array(c.id)))
    };

    const reply = await dispatchToBridge(payload, options.signal);
    if (reply.action === "fallback") {
      return origGet(options);
    }
    if (reply.action === "error") {
      throw new DomExc(reply.message, reply.name);
    }
    if (reply.action === "assertion") {
      return buildAssertionCredential(reply);
    }
    return origGet(options);
  };

  Object.defineProperty(creds, marker, { value: true, configurable: true });
  creds.create = hookedCreate as typeof creds.create;
  creds.get = hookedGet as typeof creds.get;

  return {
    uninstall: () => {
      creds.create = origCreate;
      creds.get = origGet;
      delete (creds as unknown as Record<string, unknown>)[marker];
    }
  };
}

if (typeof window !== "undefined") {
  installMainWorldWebAuthnHook(window);
}
