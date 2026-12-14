import { getBrowserApi } from "../shared/browserApi.js";
import type { BgRequest } from "../shared/protocol.js";
import { mountFillConfirmation } from "./fillConfirm.js";

interface BgEnvelope<T> {
  ok: boolean;
  data?: T;
  error?: string;
}

const api = getBrowserApi();

async function sendBg<T>(request: BgRequest): Promise<T> {
  const response = await api.runtime.sendMessage<BgEnvelope<T>>(request);
  if (!response || !response.ok) {
    throw new Error(response?.error || "Background request failed");
  }
  return response.data as T;
}

const root = document.getElementById("dern-fill-confirmation");
if (root) {
  void mountFillConfirmation(document, window, root, {
    token: window.location.hash.slice(1),
    send: sendBg
  });
}
