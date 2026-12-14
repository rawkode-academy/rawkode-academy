import { validateWebAuthnRpAndOrigin } from "../shared/origin.js";
import type {
  PasskeyAssertionPayload,
  PasskeyAssertionResult,
  PasskeyCreatePayload,
  PasskeyCreatedResult,
  PasskeyOptionSummary
} from "../shared/protocol.js";
import {
  dernMayHandleWebAuthn,
  WEBAUTHN_REQ_EVENT,
  WEBAUTHN_RES_PREFIX,
  type WebAuthnBridgeRequestPayload,
  type WebAuthnBridgeResponsePayload
} from "./pageWebAuthn.js";
import type { ClosedShadowUi } from "./shadowUi.js";

export interface WebAuthnBackendClient {
  lookupPasskeysForRp(
    rpId: string,
    pageUrl: string,
    allowCredentials: string[]
  ): Promise<{ locked: boolean; options: PasskeyOptionSummary[] }>;
  createPasskey(
    pageUrl: string,
    request: Omit<PasskeyCreatePayload, "origin">
  ): Promise<PasskeyCreatedResult>;
  getPasskeyAssertion(
    pageUrl: string,
    request: Omit<PasskeyAssertionPayload, "origin">
  ): Promise<PasskeyAssertionResult>;
}

const SUPPORTED_COSE_ALGS = new Set([-7, -8]);

function pickSupportedAlg(params?: number[]): number | null {
  if (!params || params.length === 0) return -7;
  for (const alg of params) {
    if (SUPPORTED_COSE_ALGS.has(alg)) return alg;
  }
  return null;
}

export class IsolatedWebAuthnBridge {
  private readonly win: Window;
  private readonly ui: ClosedShadowUi;
  private readonly backend: WebAuthnBackendClient;
  private listener: ((ev: Event) => void) | null = null;

  constructor(win: Window, ui: ClosedShadowUi, backend: WebAuthnBackendClient) {
    this.win = win;
    this.ui = ui;
    this.backend = backend;
  }

  start(): () => void {
    const handler = (ev: Event) => {
      const detail = (ev as CustomEvent<WebAuthnBridgeRequestPayload>).detail;
      if (!detail || typeof detail.requestId !== "string") return;
      void this.handleBridgeRequest(detail);
    };
    this.listener = handler;
    this.win.addEventListener(WEBAUTHN_REQ_EVENT, handler);
    return () => {
      if (this.listener) {
        this.win.removeEventListener(WEBAUTHN_REQ_EVENT, this.listener);
        this.listener = null;
      }
    };
  }

  private reply(requestId: string, payload: WebAuthnBridgeResponsePayload): void {
    const CustomEvt = (this.win as unknown as { CustomEvent?: typeof CustomEvent }).CustomEvent ?? CustomEvent;
    this.win.dispatchEvent(new CustomEvt(`${WEBAUTHN_RES_PREFIX}${requestId}`, { detail: payload }));
  }

  async handleBridgeRequest(req: WebAuthnBridgeRequestPayload): Promise<void> {
    // The page can dispatch bridge requests without going through the hook,
    // so the frame and activation rules are enforced here as well.
    if (req.op !== "create" && req.op !== "get") return;
    if (!dernMayHandleWebAuthn(this.win, req.op)) {
      this.reply(req.requestId, { action: "fallback" });
      return;
    }
    const frameOrigin = this.win.location?.origin ?? "";
    const frameUrl = this.win.location?.href ?? "";
    const rpCheck = validateWebAuthnRpAndOrigin(req.rpId, frameOrigin);
    if (!rpCheck.ok) {
      this.reply(req.requestId, {
        action: "error",
        name: "SecurityError",
        message: rpCheck.reason
      });
      return;
    }

    if (req.op === "create") {
      await this.handleCreate(req, rpCheck.rpId, rpCheck.origin, frameUrl);
    } else {
      await this.handleGet(req, rpCheck.rpId, rpCheck.origin, frameUrl);
    }
  }

  private async handleCreate(
    req: WebAuthnBridgeRequestPayload,
    rpId: string,
    origin: string,
    frameUrl: string
  ): Promise<void> {
    const selectedAlg = pickSupportedAlg(req.pubKeyCredParams);
    if (selectedAlg === null) {
      // Relying party requested an algorithm unsupported by Dern (fall back to device authenticator)
      this.reply(req.requestId, { action: "fallback" });
      return;
    }

    const existing = await this.backend
      .lookupPasskeysForRp(rpId, frameUrl, [])
      .catch(() => ({ locked: true, options: [] as PasskeyOptionSummary[] }));

    // Whether Dern holds an excluded credential is only revealed once the user
    // has approved the sheet, as WebAuthn requires; replying before that would
    // let any page test which of its credential IDs this user has.
    const excludeSet = new Set(req.excludeCredentials ?? []);
    const holdsExcludedCredential = existing.options.some((opt) =>
      excludeSet.has(opt.credentialIdB64)
    );

    this.ui.showPasskeyCreateSheet({
      rpId,
      origin,
      userName: req.userName || "Account",
      locked: existing.locked,
      onApproveDern: () => {
        if (holdsExcludedCredential) {
          this.reply(req.requestId, {
            action: "error",
            name: "InvalidStateError",
            message: "Credential already exists in excludeCredentials"
          });
          return;
        }
        void this.backend
          .createPasskey(frameUrl, {
            rpId,
            rpName: req.rpName ?? null,
            userName: req.userName || "user",
            userDisplayName: req.userDisplayName ?? null,
            userHandleB64: req.userHandleB64 ?? "",
            challengeB64: req.challengeB64,
            alg: selectedAlg,
            excludeCredentials: req.excludeCredentials ?? []
          })
          .then((res) => {
            this.reply(req.requestId, {
              action: "created",
              credentialIdB64: res.credentialIdB64,
              attestationObjectB64: res.attestationObjectB64,
              clientDataJsonB64: res.clientDataJsonB64,
              authenticatorDataB64: res.authenticatorDataB64,
              publicKeySpkiB64: res.publicKeySpkiB64,
              alg: res.alg
            });
          })
          .catch((err) => {
            const msg = err instanceof Error ? err.message : String(err);
            const name = /exclude/i.test(msg) ? "InvalidStateError" : "NotAllowedError";
            this.reply(req.requestId, { action: "error", name, message: msg });
          });
      },
      onHardwareFallback: () => {
        this.reply(req.requestId, { action: "fallback" });
      },
      onCancel: () => {
        this.reply(req.requestId, {
          action: "error",
          name: "NotAllowedError",
          message: "User cancelled passkey creation"
        });
      }
    });
  }

  private async handleGet(
    req: WebAuthnBridgeRequestPayload,
    rpId: string,
    origin: string,
    frameUrl: string
  ): Promise<void> {
    const allow = req.allowCredentials ?? [];
    const lookup = await this.backend
      .lookupPasskeysForRp(rpId, frameUrl, allow)
      .catch(() => ({ locked: true, options: [] as PasskeyOptionSummary[] }));

    this.ui.showPasskeyGetSheet({
      rpId,
      origin,
      options: lookup.options,
      locked: lookup.locked,
      onSelectPasskey: (choice) => {
        void this.backend
          .getPasskeyAssertion(frameUrl, {
            rpId,
            challengeB64: req.challengeB64,
            allowCredentials: allow.length > 0 ? allow : [choice.credentialIdB64],
            itemId: choice.itemId
          })
          .then((res) => {
            this.reply(req.requestId, {
              action: "assertion",
              credentialIdB64: res.credentialIdB64,
              userHandleB64: res.userHandleB64,
              authenticatorDataB64: res.authenticatorDataB64,
              clientDataJsonB64: res.clientDataJsonB64,
              signatureB64: res.signatureB64
            });
          })
          .catch((err) => {
            this.reply(req.requestId, {
              action: "error",
              name: "NotAllowedError",
              message: err instanceof Error ? err.message : String(err)
            });
          });
      },
      onHardwareFallback: () => {
        this.reply(req.requestId, { action: "fallback" });
      },
      onCancel: () => {
        this.reply(req.requestId, {
          action: "error",
          name: "NotAllowedError",
          message: "User cancelled passkey sign-in"
        });
      }
    });
  }
}
