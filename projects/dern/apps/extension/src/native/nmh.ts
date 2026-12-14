import { getBrowserApi, resolveExtensionOrigin, type NativePortLike } from "../shared/browserApi.js";
import {
  AgentProtocolError,
  MAX_NMH_FRAME_BYTES,
  NMH_HOST_NAME,
  type AgentRequest,
  type AgentResponse,
  type AgentStatus,
  type NmhWireMessage,
  type SessionConnectionState
} from "../shared/protocol.js";
import { NmhClientSession, PendingNmhClientHandshake } from "./crypto.js";

const encoder = new TextEncoder();
const decoder = new TextDecoder("utf-8", { fatal: true });

/**
 * Encodes a `NmhWireMessage` as a 4-byte little-endian length-prefixed JSON
 * frame bounded to 1 MiB (`MAX_NMH_FRAME_BYTES`), matching `write_nmh_frame_sync`.
 */
export function encodeNmhFrame(msg: NmhWireMessage): Uint8Array {
  const payload = encoder.encode(JSON.stringify(msg));
  if (payload.length === 0 || payload.length > MAX_NMH_FRAME_BYTES) {
    throw new AgentProtocolError(
      "protocol",
      `NMH frame size ${payload.length} out of bounds (1..=${MAX_NMH_FRAME_BYTES})`
    );
  }
  const out = new Uint8Array(4 + payload.length);
  new DataView(out.buffer).setUint32(0, payload.length, true);
  out.set(payload, 4);
  return out;
}

/**
 * Decodes one 4-byte little-endian length-prefixed JSON frame from `buffer`.
 * Returns `null` if incomplete, throws if frame size exceeds 1 MiB or is 0.
 */
export function decodeNmhFrame(
  buffer: Uint8Array
): { message: NmhWireMessage; bytesRead: number } | null {
  if (buffer.length < 4) return null;
  const len = new DataView(buffer.buffer, buffer.byteOffset, 4).getUint32(0, true);
  if (len === 0 || len > MAX_NMH_FRAME_BYTES) {
    throw new AgentProtocolError(
      "protocol",
      `NMH frame size ${len} exceeds maximum ${MAX_NMH_FRAME_BYTES}`
    );
  }
  if (buffer.length < 4 + len) return null;
  const jsonBytes = buffer.subarray(4, 4 + len);
  const message = JSON.parse(decoder.decode(jsonBytes)) as NmhWireMessage;
  return { message, bytesRead: 4 + len };
}

export function assertValidWireFrameSize(msg: NmhWireMessage): void {
  const payload = encoder.encode(JSON.stringify(msg));
  if (payload.length === 0 || payload.length > MAX_NMH_FRAME_BYTES) {
    throw new AgentProtocolError(
      "protocol",
      `NMH frame size ${payload.length} out of bounds (1..=${MAX_NMH_FRAME_BYTES})`
    );
  }
}

export type PortFactory = () => NativePortLike;

interface PendingWaiter {
  resolve: (msg: NmhWireMessage) => void;
  reject: (err: Error) => void;
  timer: ReturnType<typeof setTimeout>;
}

export class NmhClient {
  private readonly portFactory: PortFactory;
  private readonly originResolver: () => string;
  private readonly requestTimeoutMs: number;

  private port: NativePortLike | null = null;
  private session: NmhClientSession | null = null;
  private waiter: PendingWaiter | null = null;
  private serialQueue: Promise<unknown> = Promise.resolve();
  private connectPromise: Promise<SessionConnectionState> | null = null;

  private lastError: string | null = null;
  private lastStatus: AgentStatus | null = null;
  private listeners = new Set<(state: SessionConnectionState) => void>();

  constructor(opts?: {
    portFactory?: PortFactory;
    originResolver?: () => string;
    requestTimeoutMs?: number;
  }) {
    this.portFactory =
      opts?.portFactory ?? (() => getBrowserApi().runtime.connectNative(NMH_HOST_NAME));
    this.originResolver =
      opts?.originResolver ?? (() => resolveExtensionOrigin(getBrowserApi().runtime));
    this.requestTimeoutMs = opts?.requestTimeoutMs ?? 15_000;
  }

  onStateChange(cb: (state: SessionConnectionState) => void): () => void {
    this.listeners.add(cb);
    return () => this.listeners.delete(cb);
  }

  private emitState(): void {
    const snap = this.getState();
    for (const cb of this.listeners) {
      try {
        cb(snap);
      } catch {
        // Ignore listener errors
      }
    }
  }

  getState(): SessionConnectionState {
    return {
      connected: this.port !== null && this.session !== null && !this.session.isClosed(),
      paired: this.session ? !this.session.pairingRequired : false,
      pairingRequired: this.session ? this.session.pairingRequired : false,
      sessionId: this.session?.sessionId ?? null,
      sasCode: this.session?.sasCode ?? null,
      origin: this.session?.origin ?? null,
      lastError: this.lastError,
      agentStatus: this.lastStatus
    };
  }

  private attachPortHandlers(port: NativePortLike): void {
    port.onMessage.addListener((raw) => {
      const waiter = this.waiter;
      if (!waiter) return;
      this.waiter = null;
      clearTimeout(waiter.timer);
      if (!raw || typeof raw !== "object" || typeof (raw as NmhWireMessage).type !== "string") {
        waiter.reject(new AgentProtocolError("protocol", "malformed NMH wire message from host"));
        return;
      }
      waiter.resolve(raw as NmhWireMessage);
    });

    port.onDisconnect.addListener(() => {
      const apiErr = (() => {
        try {
          return getBrowserApi().runtime.lastError?.message;
        } catch {
          return undefined;
        }
      })();
      const msg = apiErr || "Native Messaging host disconnected";
      this.teardown(msg);
    });
  }

  private sendAndAwaitWire(msg: NmhWireMessage): Promise<NmhWireMessage> {
    if (!this.port) {
      return Promise.reject(new AgentProtocolError("internal", "Native Messaging port not connected"));
    }
    if (this.waiter) {
      return Promise.reject(new AgentProtocolError("protocol", "concurrent NMH request in flight"));
    }
    assertValidWireFrameSize(msg);

    return new Promise<NmhWireMessage>((resolve, reject) => {
      const timer = setTimeout(() => {
        if (this.waiter) {
          this.waiter = null;
          reject(new AgentProtocolError("internal", "NMH request timed out"));
        }
      }, this.requestTimeoutMs);

      this.waiter = { resolve, reject, timer };
      try {
        this.port!.postMessage(msg);
      } catch (err) {
        this.waiter = null;
        clearTimeout(timer);
        reject(err instanceof Error ? err : new Error(String(err)));
      }
    });
  }

  private teardown(reason: string | null): void {
    if (this.waiter) {
      const w = this.waiter;
      this.waiter = null;
      clearTimeout(w.timer);
      w.reject(new AgentProtocolError("internal", reason ?? "NMH connection closed"));
    }
    if (this.session) {
      this.session.zeroize();
      this.session = null;
    }
    if (this.port) {
      try {
        this.port.disconnect();
      } catch {
        // Ignore disconnect error
      }
      this.port = null;
    }
    this.lastStatus = null;
    if (reason) {
      this.lastError = reason;
    }
    this.emitState();
  }

  disconnect(): void {
    this.teardown(null);
  }

  async connect(): Promise<SessionConnectionState> {
    if (this.port && this.session && !this.session.isClosed()) {
      return this.getState();
    }
    if (this.connectPromise) {
      return this.connectPromise;
    }
    this.connectPromise = (async () => {
      this.teardown(null);
      this.lastError = null;
      const origin = this.originResolver();
      const port = this.portFactory();
      this.port = port;
      this.attachPortHandlers(port);

      const { pending, hello } = PendingNmhClientHandshake.initiate(origin);
      try {
        const reply = await this.sendAndAwaitWire(hello);
        const { session, reveal } = pending.complete(reply);
        try {
          session.acceptNonceAcknowledgement(await this.sendAndAwaitWire(reveal));
        } catch (err) {
          session.zeroize();
          throw err;
        }
        this.session = session;
        await this.syncStatusLocked();
        this.emitState();
        return this.getState();
      } catch (err) {
        pending.zeroize();
        const message = err instanceof Error ? err.message : String(err);
        this.teardown(message);
        throw err;
      } finally {
        this.connectPromise = null;
      }
    })();
    return this.connectPromise;
  }

  async confirmPairingOnWire(sasCode: string): Promise<boolean> {
    return this.enqueue(async () => {
      if (!this.session || !this.port) {
        throw new AgentProtocolError("internal", "NMH session not established");
      }
      const wire: NmhWireMessage = {
        type: "confirmPairing",
        session_id: this.session.sessionId,
        sas_code: sasCode.trim()
      };
      const reply = await this.sendAndAwaitWire(wire);
      if (reply.type === "error") {
        throw new AgentProtocolError(reply.code, reply.message);
      }
      if (reply.type !== "confirmPairing") {
        throw new AgentProtocolError("protocol", `unexpected wire message ${reply.type}`);
      }
      this.session.pairingRequired = false;
      this.emitState();
      return true;
    });
  }

  private async syncStatusLocked(): Promise<AgentStatus | null> {
    if (!this.session || !this.port) return null;
    const wireReq = this.session.sealRequest({ op: "status" });
    const wireResp = await this.sendAndAwaitWire(wireReq);
    const resp = this.session.openResponse(wireResp);
    if (resp.status === "status") {
      this.lastStatus = resp;
      return resp;
    }
    return null;
  }

  async call(req: AgentRequest): Promise<AgentResponse> {
    if (!this.port || !this.session || this.session.isClosed()) {
      await this.connect();
    }
    return this.enqueue(async () => {
      if (!this.port || !this.session || this.session.isClosed()) {
        throw new AgentProtocolError("internal", "NMH session unavailable");
      }
      const wireReq = this.session.sealRequest(req);
      const wireResp = await this.sendAndAwaitWire(wireReq);
      const resp = this.session.openResponse(wireResp);

      if (resp.status === "status") {
        this.lastStatus = resp;
        this.emitState();
      } else if (resp.status === "ok" && req.op === "lock") {
        if (this.lastStatus) {
          this.lastStatus = {
            ...this.lastStatus,
            unlocked: false,
            idleRemainingSecs: null,
            lastLockReason: "manual"
          };
        }
        this.emitState();
      } else if (resp.status === "error") {
        if (resp.code === "locked") {
          if (this.lastStatus) {
            this.lastStatus = { ...this.lastStatus, unlocked: false, idleRemainingSecs: null };
          }
          this.emitState();
        } else if (resp.code === "pairingRequired") {
          this.session.pairingRequired = true;
          this.emitState();
        }
        throw new AgentProtocolError(resp.code, resp.message);
      } else if (this.session.pairingRequired && req.op !== "status") {
        // Any non-status request that succeeded proves pairing has been confirmed!
        this.session.pairingRequired = false;
        this.emitState();
      }
      return resp;
    });
  }

  async syncStatus(): Promise<SessionConnectionState> {
    if (!this.port || !this.session || this.session.isClosed()) {
      try {
        await this.connect();
        return this.getState();
      } catch (err) {
        this.lastError = err instanceof Error ? err.message : String(err);
        return this.getState();
      }
    }
    await this.call({ op: "status" });
    return this.getState();
  }

  private enqueue<T>(fn: () => Promise<T>): Promise<T> {
    const next = this.serialQueue.then(fn, fn);
    this.serialQueue = next.then(
      () => undefined,
      () => undefined
    );
    return next;
  }
}
