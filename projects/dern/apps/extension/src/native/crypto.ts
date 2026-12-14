import { chacha20poly1305, xchacha20poly1305 } from "@noble/ciphers/chacha.js";
import { expand as hkdfExpand, extract as hkdfExtract } from "@noble/hashes/hkdf.js";
import { sha256 } from "@noble/hashes/sha2.js";
import { ml_kem768_x25519 } from "@noble/post-quantum/hybrid.js";
import {
  AgentProtocolError,
  NMH_PROTOCOL_VERSION,
  type AgentRequest,
  type AgentResponse,
  type NmhWireMessage
} from "../shared/protocol.js";

const textEncoder = new TextEncoder();
const textDecoder = new TextDecoder("utf-8", { fatal: true });

export const XWING_PUBLIC_KEY_BYTES = 1216;
export const XWING_CIPHERTEXT_BYTES = 1120;
export const NONCE_32_BYTES = 32;
export const XCHACHA_NONCE_BYTES = 24;

export function zeroizeBytes(buf: Uint8Array | null | undefined): void {
  if (buf) {
    buf.fill(0);
  }
}

export function randomBytes(len: number): Uint8Array {
  const out = new Uint8Array(len);
  globalThis.crypto.getRandomValues(out);
  return out;
}

export function constantTimeEqual(a: Uint8Array, b: Uint8Array): boolean {
  let diff = a.length ^ b.length;
  const maxLen = Math.max(a.length, b.length);
  for (let i = 0; i < maxLen; i += 1) {
    diff |= (a[i] ?? 0) ^ (b[i] ?? 0);
  }
  return diff === 0;
}

export function concatBytes(...parts: Uint8Array[]): Uint8Array {
  const total = parts.reduce((acc, p) => acc + p.length, 0);
  const out = new Uint8Array(total);
  let offset = 0;
  for (const part of parts) {
    out.set(part, offset);
    offset += part.length;
  }
  return out;
}

export function base64StdEncode(bytes: Uint8Array): string {
  let binary = "";
  const chunk = 0x8000;
  for (let i = 0; i < bytes.length; i += chunk) {
    binary += String.fromCharCode(...bytes.subarray(i, i + chunk));
  }
  return btoa(binary);
}

export function base64StdDecode(b64: string): Uint8Array {
  if (typeof b64 !== "string" || b64.length === 0) {
    throw new AgentProtocolError("protocol", "empty base64 string");
  }
  try {
    const normalized = b64.trim();
    const bin = atob(normalized);
    const out = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i += 1) {
      out[i] = bin.charCodeAt(i);
    }
    return out;
  } catch (err) {
    throw new AgentProtocolError(
      "protocol",
      `invalid base64: ${err instanceof Error ? err.message : String(err)}`
    );
  }
}

export function base64UrlEncode(bytes: Uint8Array): string {
  return base64StdEncode(bytes).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/g, "");
}

export function base64UrlDecode(b64url: string): Uint8Array {
  const clean = b64url.trim().replace(/-/g, "+").replace(/_/g, "/");
  const padLen = (4 - (clean.length % 4)) % 4;
  return base64StdDecode(clean + "=".repeat(padLen));
}

export function base64AnyDecode(b64: string): Uint8Array {
  const clean = b64.trim().replace(/-/g, "+").replace(/_/g, "/");
  const padLen = (4 - (clean.length % 4)) % 4;
  return base64StdDecode(clean + "=".repeat(padLen));
}

/**
 * Domain-separated, length-prefixed transcript matching
 * `dern_core::encoding::Transcript` (`crates/dern-core/src/encoding.rs`) byte-for-byte.
 * Uses 4-byte BIG-ENDIAN length prefixes and 8-byte BIG-ENDIAN u64 values.
 */
export class DernTranscript {
  private chunks: Uint8Array[] = [];
  private totalBytes = 0;

  constructor(domain: string) {
    this.append("domain", textEncoder.encode(domain));
  }

  append(label: string, value: Uint8Array): this {
    const labelBytes = textEncoder.encode(label);
    for (const part of [labelBytes, value]) {
      const lenBuf = new Uint8Array(4);
      new DataView(lenBuf.buffer).setUint32(0, part.length, false);
      this.chunks.push(lenBuf, part);
      this.totalBytes += 4 + part.length;
    }
    return this;
  }

  appendStr(label: string, value: string): this {
    return this.append(label, textEncoder.encode(value));
  }

  appendU64(label: string, value: number | bigint): this {
    const buf = new Uint8Array(8);
    new DataView(buf.buffer).setBigUint64(0, BigInt(value), false);
    return this.append(label, buf);
  }

  toBytes(): Uint8Array {
    const out = new Uint8Array(this.totalBytes);
    let offset = 0;
    for (const chunk of this.chunks) {
      out.set(chunk, offset);
      offset += chunk.length;
    }
    return out;
  }
}

function kemDemKey(shared: Uint8Array, enc: Uint8Array, info: Uint8Array): Uint8Array {
  const ctx = concatBytes(textEncoder.encode("dern/v1/kem-dem"), info);
  const prk = hkdfExtract(sha256, shared, enc);
  try {
    return hkdfExpand(sha256, prk, ctx, 32);
  } finally {
    zeroizeBytes(prk);
  }
}

export function kemDemSeal(
  recipientPubKey: Uint8Array,
  info: Uint8Array,
  aad: Uint8Array,
  plaintext: Uint8Array
): { enc: Uint8Array; ct: Uint8Array } {
  const { cipherText: enc, sharedSecret: shared } = ml_kem768_x25519.encapsulate(recipientPubKey);
  const key = kemDemKey(shared, enc, info);
  try {
    const zeroNonce = new Uint8Array(12);
    const ct = chacha20poly1305(key, zeroNonce, aad).encrypt(plaintext);
    return { enc, ct };
  } finally {
    zeroizeBytes(shared);
    zeroizeBytes(key);
  }
}

export function kemDemOpen(
  kemSeed: Uint8Array,
  info: Uint8Array,
  aad: Uint8Array,
  enc: Uint8Array,
  ct: Uint8Array
): Uint8Array {
  if (enc.length !== XWING_CIPHERTEXT_BYTES) {
    throw new AgentProtocolError(
      "protocol",
      `expected ${XWING_CIPHERTEXT_BYTES}-byte X-Wing ciphertext, got ${enc.length}`
    );
  }
  const shared = ml_kem768_x25519.decapsulate(enc, kemSeed);
  const key = kemDemKey(shared, enc, info);
  try {
    const zeroNonce = new Uint8Array(12);
    return chacha20poly1305(key, zeroNonce, aad).decrypt(ct);
  } catch {
    throw new AgentProtocolError("internal", "NMH X-Wing handshake decryption failed");
  } finally {
    zeroizeBytes(shared);
    zeroizeBytes(key);
  }
}

function handshakeAad(
  version: number,
  origin: string,
  sessionId: string,
  clientNonceCommitment: Uint8Array,
  serverNonce: Uint8Array
): Uint8Array {
  return new DernTranscript("dern/v2/nmh-handshake-aad")
    .appendU64("version", version)
    .appendStr("origin", origin)
    .appendStr("session_id", sessionId)
    .append("client_nonce_commitment", clientNonceCommitment)
    .append("server_nonce", serverNonce)
    .toBytes();
}

/**
 * SHA-256 commitment to the client nonce, matching `client_nonce_commitment` in
 * `crates/dern-agent/src/nmh.rs`. `hello` carries only this commitment; the
 * nonce itself is revealed after `serverHello`, so the agent (or a relay in
 * the middle) must fix its values before it can know the SAS code.
 */
export function clientNonceCommitment(clientNonce: Uint8Array): Uint8Array {
  return sha256(
    new DernTranscript("dern/v2/nmh-client-nonce-commitment")
      .append("client_nonce", clientNonce)
      .toBytes()
  );
}

function frameAad(
  sessionId: string,
  origin: string,
  direction: "c2s" | "s2c",
  seq: bigint
): Uint8Array {
  return new DernTranscript("dern/v1/nmh-frame")
    .appendU64("version", NMH_PROTOCOL_VERSION)
    .appendStr("session_id", sessionId)
    .appendStr("origin", origin)
    .appendStr("dir", direction)
    .appendU64("seq", seq)
    .toBytes();
}

/**
 * Fields of `hello` and `serverHello` that the channel keys and SAS code are
 * bound to, matching `HandshakeTranscript` in `crates/dern-agent/src/nmh.rs`.
 * A relay that swaps the X-Wing key or changes any other field leaves the two
 * sides with different keys and different codes.
 */
export interface HandshakeTranscript {
  version: number;
  origin: string;
  clientNonceCommitment: Uint8Array;
  clientKemPublicKey: Uint8Array;
  sessionId: string;
  serverNonce: Uint8Array;
  kemEncapsulation: Uint8Array;
  kemCiphertext: Uint8Array;
  pairingRequired: boolean;
}

export function handshakeTranscriptHash(transcript: HandshakeTranscript): Uint8Array {
  return sha256(
    new DernTranscript("dern/v2/nmh-handshake-transcript")
      .appendU64("version", transcript.version)
      .appendStr("origin", transcript.origin)
      .append("client_nonce_commitment", transcript.clientNonceCommitment)
      .append("client_kem_pub", transcript.clientKemPublicKey)
      .appendStr("session_id", transcript.sessionId)
      .append("server_nonce", transcript.serverNonce)
      .append("kem_enc", transcript.kemEncapsulation)
      .append("kem_ct", transcript.kemCiphertext)
      .appendU64("pairing_required", transcript.pairingRequired ? 1 : 0)
      .toBytes()
  );
}

export function deriveChannelKeys(
  sessionSecret: Uint8Array,
  clientNonce: Uint8Array,
  transcriptHash: Uint8Array
): { c2sKey: Uint8Array; s2cKey: Uint8Array; sasCode: string } {
  const salt = concatBytes(clientNonce, transcriptHash);
  const prk = hkdfExtract(sha256, sessionSecret, salt);
  const info = (label: string): Uint8Array =>
    new DernTranscript(label).append("transcript", transcriptHash).toBytes();
  try {
    const c2sKey = hkdfExpand(sha256, prk, info("dern/v2/nmh-c2s"), 32);
    const s2cKey = hkdfExpand(sha256, prk, info("dern/v2/nmh-s2c"), 32);
    const sasBytes = hkdfExpand(sha256, prk, info("dern/v2/nmh-sas"), 4);
    try {
      const sasNum = new DataView(sasBytes.buffer, sasBytes.byteOffset, 4).getUint32(0, false) % 1_000_000;
      const sasCode = String(sasNum).padStart(6, "0");
      return { c2sKey, s2cKey, sasCode };
    } finally {
      zeroizeBytes(sasBytes);
    }
  } finally {
    zeroizeBytes(salt);
    zeroizeBytes(prk);
  }
}

function decodeExact32(b64: string, label: string): Uint8Array {
  const raw = base64StdDecode(b64);
  if (raw.length !== 32) {
    zeroizeBytes(raw);
    throw new AgentProtocolError("protocol", `expected 32 bytes for ${label}, got ${raw.length}`);
  }
  return raw;
}

interface KemSessionPayload {
  session_secret_b64: string;
  server_nonce_b64: string;
}

export class PendingNmhClientHandshake {
  readonly origin: string;
  private clientNonce: Uint8Array;
  private kemSeed: Uint8Array;
  private readonly kemPublicKey: Uint8Array;
  private completed = false;

  private constructor(
    origin: string,
    clientNonce: Uint8Array,
    kemSeed: Uint8Array,
    kemPublicKey: Uint8Array
  ) {
    this.origin = origin;
    this.clientNonce = clientNonce;
    this.kemSeed = kemSeed;
    this.kemPublicKey = kemPublicKey;
  }

  static initiate(origin: string): { pending: PendingNmhClientHandshake; hello: NmhWireMessage } {
    const kemSeed = randomBytes(32);
    const { publicKey, secretKey } = ml_kem768_x25519.keygen(kemSeed);
    zeroizeBytes(secretKey);
    if (publicKey.length !== XWING_PUBLIC_KEY_BYTES) {
      zeroizeBytes(kemSeed);
      throw new Error(`unexpected X-Wing public key length: ${publicKey.length}`);
    }
    const clientNonce = randomBytes(NONCE_32_BYTES);
    const pending = new PendingNmhClientHandshake(origin, clientNonce, kemSeed, publicKey);
    const hello: NmhWireMessage = {
      type: "hello",
      version: NMH_PROTOCOL_VERSION,
      origin,
      client_nonce_commitment_b64: base64StdEncode(clientNonceCommitment(clientNonce)),
      client_kem_pub_b64: base64StdEncode(publicKey)
    };
    return { pending, hello };
  }

  /**
   * Completes the handshake with the agent's `serverHello`. Returns the
   * session and the `revealNonce` message to send next; the agent answers it
   * with `nonceAccepted` (see `NmhClientSession.acceptNonceAcknowledgement`).
   */
  complete(msg: NmhWireMessage): { session: NmhClientSession; reveal: NmhWireMessage } {
    if (this.completed) {
      throw new AgentProtocolError("protocol", "NMH handshake already completed");
    }
    this.completed = true;
    try {
      if (msg.type === "error") {
        // A dern-agent older than NMH protocol 2 cannot parse this hello.
        throw new AgentProtocolError(
          msg.code,
          `${msg.message} (NMH protocol ${NMH_PROTOCOL_VERSION}: update dern-agent and the browser extension together)`
        );
      }
      if (msg.type !== "serverHello") {
        throw new AgentProtocolError("protocol", `expected serverHello during NMH handshake, got ${msg.type}`);
      }
      if (msg.version !== NMH_PROTOCOL_VERSION) {
        throw new AgentProtocolError("protocol", `unsupported NMH version ${msg.version}`);
      }

      const serverNonce = decodeExact32(msg.server_nonce_b64, "server_nonce");
      const enc = base64StdDecode(msg.kem_enc_b64);
      const ct = base64StdDecode(msg.kem_ct_b64);
      const aad = handshakeAad(
        msg.version,
        this.origin,
        msg.session_id,
        clientNonceCommitment(this.clientNonce),
        serverNonce
      );
      const plainBytes = kemDemOpen(
        this.kemSeed,
        textEncoder.encode("dern/v1/nmh-handshake"),
        aad,
        enc,
        ct
      );
      let payload: KemSessionPayload;
      try {
        payload = JSON.parse(textDecoder.decode(plainBytes)) as KemSessionPayload;
      } finally {
        zeroizeBytes(plainBytes);
      }
      const payloadNonce = decodeExact32(payload.server_nonce_b64, "payload server_nonce");
      try {
        if (!constantTimeEqual(payloadNonce, serverNonce)) {
          throw new AgentProtocolError("internal", "NMH server nonce binding mismatch");
        }
      } finally {
        zeroizeBytes(payloadNonce);
      }

      const sessionSecret = decodeExact32(payload.session_secret_b64, "session_secret");
      try {
        const transcriptHash = handshakeTranscriptHash({
          version: msg.version,
          origin: this.origin,
          clientNonceCommitment: clientNonceCommitment(this.clientNonce),
          clientKemPublicKey: this.kemPublicKey,
          sessionId: msg.session_id,
          serverNonce,
          kemEncapsulation: enc,
          kemCiphertext: ct,
          pairingRequired: msg.pairing_required
        });
        const { c2sKey, s2cKey, sasCode } = deriveChannelKeys(
          sessionSecret,
          this.clientNonce,
          transcriptHash
        );
        const session = new NmhClientSession(
          msg.session_id,
          this.origin,
          c2sKey,
          s2cKey,
          sasCode,
          msg.pairing_required
        );
        const reveal: NmhWireMessage = {
          type: "revealNonce",
          session_id: msg.session_id,
          client_nonce_b64: base64StdEncode(this.clientNonce)
        };
        return { session, reveal };
      } finally {
        zeroizeBytes(sessionSecret);
        zeroizeBytes(serverNonce);
      }
    } finally {
      this.zeroize();
    }
  }

  zeroize(): void {
    zeroizeBytes(this.clientNonce);
    zeroizeBytes(this.kemSeed);
  }
}

export class NmhClientSession {
  readonly sessionId: string;
  readonly origin: string;
  readonly sasCode: string;
  pairingRequired: boolean;
  private c2sKey: Uint8Array;
  private s2cKey: Uint8Array;
  private sendSeq = 1n;
  private recvSeq = 1n;
  private closed = false;

  constructor(
    sessionId: string,
    origin: string,
    c2sKey: Uint8Array,
    s2cKey: Uint8Array,
    sasCode: string,
    pairingRequired: boolean
  ) {
    this.sessionId = sessionId;
    this.origin = origin;
    this.c2sKey = c2sKey;
    this.s2cKey = s2cKey;
    this.sasCode = sasCode;
    this.pairingRequired = pairingRequired;
  }

  isClosed(): boolean {
    return this.closed;
  }

  /** Checks the agent's reply to `revealNonce`. */
  acceptNonceAcknowledgement(msg: NmhWireMessage): void {
    if (msg.type === "error") {
      throw new AgentProtocolError(msg.code, msg.message);
    }
    if (msg.type !== "nonceAccepted" || msg.session_id !== this.sessionId) {
      throw new AgentProtocolError("protocol", `expected nonceAccepted during NMH handshake, got ${msg.type}`);
    }
  }

  sealRequest(req: AgentRequest): NmhWireMessage {
    if (this.closed) {
      throw new AgentProtocolError("locked", "NMH session is closed");
    }
    const seq = this.sendSeq;
    const aad = frameAad(this.sessionId, this.origin, "c2s", seq);
    const nonce = randomBytes(XCHACHA_NONCE_BYTES);
    const plainBytes = textEncoder.encode(JSON.stringify(req));
    try {
      const ct = xchacha20poly1305(this.c2sKey, nonce, aad).encrypt(plainBytes);
      this.sendSeq = seq + 1n;
      return {
        type: "encrypted",
        session_id: this.sessionId,
        seq: Number(seq),
        nonce_b64: base64StdEncode(nonce),
        ct_b64: base64StdEncode(ct)
      };
    } finally {
      zeroizeBytes(plainBytes);
    }
  }

  openResponse(msg: NmhWireMessage): AgentResponse {
    if (this.closed) {
      throw new AgentProtocolError("locked", "NMH session is closed");
    }
    if (msg.type === "error") {
      throw new AgentProtocolError(msg.code, msg.message);
    }
    if (msg.type !== "encrypted") {
      throw new AgentProtocolError("protocol", `expected encrypted NMH wire frame, got ${msg.type}`);
    }
    if (msg.session_id !== this.sessionId) {
      throw new AgentProtocolError("unauthorized", "NMH frame session_id mismatch");
    }
    if (!Number.isSafeInteger(msg.seq) || BigInt(msg.seq) !== this.recvSeq) {
      throw new AgentProtocolError(
        "protocol",
        `NMH frame sequence mismatch: expected ${this.recvSeq.toString()}, got ${msg.seq}`
      );
    }
    const nonce = base64StdDecode(msg.nonce_b64);
    if (nonce.length !== XCHACHA_NONCE_BYTES) {
      throw new AgentProtocolError("protocol", `invalid XChaCha nonce length: ${nonce.length}`);
    }
    const ct = base64StdDecode(msg.ct_b64);
    const aad = frameAad(this.sessionId, this.origin, "s2c", this.recvSeq);
    let plainBytes: Uint8Array;
    try {
      plainBytes = xchacha20poly1305(this.s2cKey, nonce, aad).decrypt(ct);
    } catch {
      throw new AgentProtocolError("internal", "NMH frame authentication failed");
    }
    try {
      const parsed = JSON.parse(textDecoder.decode(plainBytes)) as AgentResponse;
      this.recvSeq += 1n;
      return parsed;
    } finally {
      zeroizeBytes(plainBytes);
    }
  }

  zeroize(): void {
    this.closed = true;
    zeroizeBytes(this.c2sKey);
    zeroizeBytes(this.s2cKey);
  }
}
