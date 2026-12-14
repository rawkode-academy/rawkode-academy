import { describe, expect, it } from "vitest";
import fs from "node:fs";
import path from "node:path";
import { chacha20poly1305, xchacha20poly1305 } from "@noble/ciphers/chacha.js";
import { expand as hkdfExpand, extract as hkdfExtract } from "@noble/hashes/hkdf.js";
import { sha256 } from "@noble/hashes/sha2.js";
import { ml_kem768_x25519 } from "@noble/post-quantum/hybrid.js";
import {
  DernTranscript,
  NmhClientSession,
  PendingNmhClientHandshake,
  base64StdDecode,
  base64StdEncode,
  clientNonceCommitment,
  concatBytes,
  deriveChannelKeys,
  handshakeTranscriptHash,
  kemDemOpen,
  kemDemSeal,
  randomBytes
} from "../src/native/crypto.js";
import { NmhClient, decodeNmhFrame, encodeNmhFrame } from "../src/native/nmh.js";
import type { NativePortLike } from "../src/shared/browserApi.js";
import {
  AgentProtocolError,
  MAX_NMH_FRAME_BYTES,
  type AgentRequest,
  type AgentResponse,
  type NmhWireMessage
} from "../src/shared/protocol.js";

function hexToBytes(hex: string): Uint8Array {
  const out = new Uint8Array(hex.length / 2);
  for (let i = 0; i < out.length; i += 1) {
    out[i] = Number.parseInt(hex.slice(i * 2, i * 2 + 2), 16);
  }
  return out;
}

function bytesToHex(bytes: Uint8Array): string {
  return Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
}

/**
 * Pure-TS mirror of `dern_agent::nmh::NmhServerSession` (`crates/dern-agent/src/nmh.rs`)
 * used to verify full handshake, SAS derivation, frame sequence monotonicity, and AEAD AAD.
 */
class MockAgentNmhServer {
  readonly origin = "chrome-extension://abcdefghijklmnopabcdefghijklmnop/";
  readonly sessionId = "0123456789abcdef0123456789abcdef";
  c2sKey!: Uint8Array;
  s2cKey!: Uint8Array;
  sasCode: string | null = null;
  private commitment!: Uint8Array;
  private sessionSecret!: Uint8Array;
  private transcriptHash!: Uint8Array;
  paired: boolean;
  recvSeq = 1n;
  sendSeq = 1n;

  constructor(requirePairing = true) {
    this.paired = !requirePairing;
  }

  acceptHello(hello: NmhWireMessage): NmhWireMessage {
    if (hello.type !== "hello") throw new Error("expected hello");
    const commitment = base64StdDecode(hello.client_nonce_commitment_b64);
    const clientKemPub = base64StdDecode(hello.client_kem_pub_b64);
    const serverNonce = randomBytes(32);
    const sessionSecret = randomBytes(32);
    this.commitment = commitment;
    this.sessionSecret = sessionSecret;

    const aad = new DernTranscript("dern/v2/nmh-handshake-aad")
      .appendU64("version", 2)
      .appendStr("origin", this.origin)
      .appendStr("session_id", this.sessionId)
      .append("client_nonce_commitment", commitment)
      .append("server_nonce", serverNonce)
      .toBytes();

    const payload = new TextEncoder().encode(
      JSON.stringify({
        session_secret_b64: base64StdEncode(sessionSecret),
        server_nonce_b64: base64StdEncode(serverNonce)
      })
    );
    const { enc, ct } = kemDemSeal(
      clientKemPub,
      new TextEncoder().encode("dern/v1/nmh-handshake"),
      aad,
      payload
    );

    this.transcriptHash = sha256(
      new DernTranscript("dern/v2/nmh-handshake-transcript")
        .appendU64("version", 2)
        .appendStr("origin", this.origin)
        .append("client_nonce_commitment", commitment)
        .append("client_kem_pub", clientKemPub)
        .appendStr("session_id", this.sessionId)
        .append("server_nonce", serverNonce)
        .append("kem_enc", enc)
        .append("kem_ct", ct)
        .appendU64("pairing_required", this.paired ? 0 : 1)
        .toBytes()
    );

    return {
      type: "serverHello",
      version: 2,
      session_id: this.sessionId,
      server_nonce_b64: base64StdEncode(serverNonce),
      kem_enc_b64: base64StdEncode(enc),
      kem_ct_b64: base64StdEncode(ct),
      pairing_required: !this.paired
    };
  }

  acceptReveal(reveal: NmhWireMessage): NmhWireMessage {
    if (reveal.type !== "revealNonce") throw new Error("expected revealNonce");
    const clientNonce = base64StdDecode(reveal.client_nonce_b64);
    if (bytesToHex(clientNonceCommitment(clientNonce)) !== bytesToHex(this.commitment)) {
      return { type: "error", code: "internal", message: "client nonce does not match its commitment" };
    }
    const salt = concatBytes(clientNonce, this.transcriptHash);
    const prk = hkdfExtract(sha256, this.sessionSecret, salt);
    const c2sInfo = new DernTranscript("dern/v2/nmh-c2s")
      .append("transcript", this.transcriptHash)
      .toBytes();
    const s2cInfo = new DernTranscript("dern/v2/nmh-s2c")
      .append("transcript", this.transcriptHash)
      .toBytes();
    const sasInfo = new DernTranscript("dern/v2/nmh-sas")
      .append("transcript", this.transcriptHash)
      .toBytes();

    this.c2sKey = hkdfExpand(sha256, prk, c2sInfo, 32);
    this.s2cKey = hkdfExpand(sha256, prk, s2cInfo, 32);
    const sasBytes = hkdfExpand(sha256, prk, sasInfo, 4);
    const sasNum = new DataView(sasBytes.buffer, sasBytes.byteOffset, 4).getUint32(0, false) % 1_000_000;
    this.sasCode = String(sasNum).padStart(6, "0");
    return { type: "nonceAccepted", session_id: this.sessionId };
  }

  openRequest(msg: NmhWireMessage): AgentRequest {
    if (msg.type !== "encrypted") throw new Error("expected encrypted");
    if (BigInt(msg.seq) !== this.recvSeq) throw new Error("seq mismatch");
    const aad = new DernTranscript("dern/v1/nmh-frame")
      .appendU64("version", 2)
      .appendStr("session_id", this.sessionId)
      .appendStr("origin", this.origin)
      .appendStr("dir", "c2s")
      .appendU64("seq", this.recvSeq)
      .toBytes();
    const plain = xchacha20poly1305(
      this.c2sKey,
      base64StdDecode(msg.nonce_b64),
      aad
    ).decrypt(base64StdDecode(msg.ct_b64));
    this.recvSeq += 1n;
    return JSON.parse(new TextDecoder().decode(plain)) as AgentRequest;
  }

  sealResponse(resp: AgentResponse): NmhWireMessage {
    const seq = this.sendSeq;
    const aad = new DernTranscript("dern/v1/nmh-frame")
      .appendU64("version", 2)
      .appendStr("session_id", this.sessionId)
      .appendStr("origin", this.origin)
      .appendStr("dir", "s2c")
      .appendU64("seq", seq)
      .toBytes();
    const nonce = randomBytes(24);
    const ct = xchacha20poly1305(this.s2cKey, nonce, aad).encrypt(
      new TextEncoder().encode(JSON.stringify(resp))
    );
    this.sendSeq += 1n;
    return {
      type: "encrypted",
      session_id: this.sessionId,
      seq: Number(seq),
      nonce_b64: base64StdEncode(nonce),
      ct_b64: base64StdEncode(ct)
    };
  }
}

describe("NMH Crypto, X-Wing draft-06 KAT & Framing", () => {
  it("matches all 3 X-Wing draft-06 KAT vectors from dern-core byte-for-byte", () => {
    const katPath = path.resolve(
      import.meta.dirname,
      "../../../crates/dern-core/tests/kat/x-wing-draft-06.json"
    );
    const vectors = JSON.parse(fs.readFileSync(katPath, "utf8")) as Array<{
      sk: string;
      pk: string;
      ct: string;
      ss: string;
    }>;
    expect(vectors).toHaveLength(3);
    for (const v of vectors) {
      const sk = hexToBytes(v.sk);
      const { publicKey } = ml_kem768_x25519.keygen(sk);
      expect(bytesToHex(publicKey)).toBe(v.pk);
      const ss = ml_kem768_x25519.decapsulate(hexToBytes(v.ct), sk);
      expect(bytesToHex(ss)).toBe(v.ss);
    }
  });

  it("matches dern-core Transcript ambiguity prevention and exact pinned KEM-DEM KAT ciphertext", () => {
    const t1 = new DernTranscript("d").appendStr("x", "ab").appendStr("y", "c").toBytes();
    const t2 = new DernTranscript("d").appendStr("x", "a").appendStr("y", "bc").toBytes();
    expect(bytesToHex(sha256(t1))).not.toBe(bytesToHex(sha256(t2)));

    const sk = new Uint8Array(32).fill(0x11);
    const eseed = new Uint8Array(64).fill(0x22);
    const { publicKey } = ml_kem768_x25519.keygen(sk);
    const { cipherText: katEnc, sharedSecret: katShared } = ml_kem768_x25519.encapsulate(
      publicKey,
      eseed
    );
    expect(bytesToHex(sha256(katEnc))).toBe(
      "b4b222334a17b0e6d4d7ee5af139d472312aa7530a9ce1dac17890ba5fe7f02b"
    );

    const info = new TextEncoder().encode("dern/kat/info");
    const aad = new TextEncoder().encode("dern/kat/aad");
    const pt = new TextEncoder().encode("dern known-answer plaintext");
    const demPrk = hkdfExtract(sha256, katShared, katEnc);
    const demKey = hkdfExpand(
      sha256,
      demPrk,
      concatBytes(new TextEncoder().encode("dern/v1/kem-dem"), info),
      32
    );
    const pinnedCt = chacha20poly1305(demKey, new Uint8Array(12), aad).encrypt(pt);
    expect(bytesToHex(pinnedCt)).toBe(
      "1f861e03ca36f35edc88f9655f3a8056bacc717ec76aeb8c112eaf75e78bfd4e2887592e6591a9a1d4af11"
    );

    // Decrypt the pinned Rust ciphertext using kemDemOpen
    const openedPinned = kemDemOpen(sk, info, aad, katEnc, pinnedCt);
    expect(new TextDecoder().decode(openedPinned)).toBe("dern known-answer plaintext");

    const sealed = kemDemSeal(publicKey, info, aad, pt);
    expect(sealed.enc.length).toBe(1120);
    const opened = kemDemOpen(sk, info, aad, sealed.enc, sealed.ct);
    expect(new TextDecoder().decode(opened)).toBe("dern known-answer plaintext");
    expect(() => kemDemOpen(sk, info, new TextEncoder().encode("wrong-aad"), sealed.enc, sealed.ct)).toThrow();
  });

  it("encodes and decodes 4-byte LE Native Messaging frames bounded to 1 MiB", () => {
    const msg: NmhWireMessage = {
      type: "hello",
      version: 2,
      origin: "chrome-extension://abcdefghijklmnopabcdefghijklmnop/",
      client_nonce_commitment_b64: "AAAA",
      client_kem_pub_b64: "BBBB"
    };
    const frame = encodeNmhFrame(msg);
    const view = new DataView(frame.buffer, frame.byteOffset, 4);
    expect(view.getUint32(0, true)).toBe(frame.length - 4);

    // Partial frame returns null
    expect(decodeNmhFrame(frame.subarray(0, 3))).toBeNull();
    expect(decodeNmhFrame(frame.subarray(0, frame.length - 1))).toBeNull();

    const decoded = decodeNmhFrame(frame);
    expect(decoded?.message).toEqual(msg);
    expect(decoded?.bytesRead).toBe(frame.length);

    // Reject 0-byte and > 1 MiB frames
    const zeroLen = new Uint8Array(4);
    expect(() => decodeNmhFrame(zeroLen)).toThrow(/exceeds|bounds/i);
    const oversized = new Uint8Array(4);
    new DataView(oversized.buffer).setUint32(0, MAX_NMH_FRAME_BYTES + 1, true);
    expect(() => decodeNmhFrame(oversized)).toThrow(/exceeds/i);
  });

  it("completes X-Wing handshake, derives identical 6-digit SAS, and rejects tampered/replayed frames", () => {
    const origin = "chrome-extension://abcdefghijklmnopabcdefghijklmnop/";
    const server = new MockAgentNmhServer(true);
    const { pending, hello } = PendingNmhClientHandshake.initiate(origin);
    expect(hello.type).toBe("hello");
    if (hello.type === "hello") {
      expect(base64StdDecode(hello.client_kem_pub_b64).length).toBe(1216);
      expect(base64StdDecode(hello.client_nonce_commitment_b64).length).toBe(32);
      expect(hello).not.toHaveProperty("client_nonce_b64");
    }

    const serverHello = server.acceptHello(hello);
    // The agent has no SAS code until the client reveals its nonce.
    expect(server.sasCode).toBeNull();
    const { session, reveal } = pending.complete(serverHello);
    expect(reveal.type).toBe("revealNonce");
    session.acceptNonceAcknowledgement(server.acceptReveal(reveal));
    expect(session.sasCode).toMatch(/^\d{6}$/);
    expect(session.sasCode).toBe(server.sasCode);
    expect(session.pairingRequired).toBe(true);

    // Encrypted request -> server decrypts
    const req1 = session.sealRequest({ op: "listVaults" });
    expect(JSON.stringify(req1)).not.toContain("listVaults");
    expect(server.openRequest(req1)).toEqual({ op: "listVaults" });

    // Encrypted response -> client decrypts
    const resp1 = server.sealResponse({ status: "vaults", vaults: [] });
    expect(session.openResponse(resp1)).toEqual({ status: "vaults", vaults: [] });

    // Replay or out-of-order response rejected
    expect(() => session.openResponse(resp1)).toThrow(AgentProtocolError);

    // Tampered ciphertext rejected
    const resp2 = server.sealResponse({ status: "ok" });
    if (resp2.type === "encrypted") {
      const ct = base64StdDecode(resp2.ct_b64);
      ct[0] = (ct[0] ?? 0) ^ 0xff;
      resp2.ct_b64 = base64StdEncode(ct);
    }
    expect(() => session.openResponse(resp2)).toThrow(/authentication failed/i);

    session.zeroize();
    expect(() => session.sealRequest({ op: "status" })).toThrow(/closed/i);
  });

  it("commits to the client nonce so a relay cannot pick it after serverHello", () => {
    const origin = "chrome-extension://abcdefghijklmnopabcdefghijklmnop/";
    const server = new MockAgentNmhServer(true);
    const { pending, hello } = PendingNmhClientHandshake.initiate(origin);
    const { session, reveal } = pending.complete(server.acceptHello(hello));
    if (reveal.type !== "revealNonce" || hello.type !== "hello") throw new Error("unexpected messages");
    expect(bytesToHex(clientNonceCommitment(base64StdDecode(reveal.client_nonce_b64)))).toBe(
      bytesToHex(base64StdDecode(hello.client_nonce_commitment_b64))
    );

    // Same known answer as `client_nonce_commitment_known_answer` in nmh.rs.
    expect(bytesToHex(clientNonceCommitment(new Uint8Array(32).fill(0x42)))).toBe(
      "8d16bf6bdd01cf57cd5d75fb4fbaa6f6f66455b8dc93b88fa6b0b7922409a145"
    );

    const forged: NmhWireMessage = { ...reveal, client_nonce_b64: base64StdEncode(randomBytes(32)) };
    const rejection = server.acceptReveal(forged);
    expect(rejection.type).toBe("error");
    expect(server.sasCode).toBeNull();
    expect(() => session.acceptNonceAcknowledgement(rejection)).toThrow(AgentProtocolError);
    expect(() =>
      session.acceptNonceAcknowledgement({ type: "nonceAccepted", session_id: "someone-else" })
    ).toThrow(/nonceAccepted/);
  });

  it("derives the same transcript hash, channel key and SAS code as the agent", () => {
    // Same known answers as `channel_key_derivation_known_answer` in nmh.rs.
    const transcriptHash = handshakeTranscriptHash({
      version: 2,
      origin: "chrome-extension://abcdefghijklmnopabcdefghijklmnop/",
      clientNonceCommitment: new Uint8Array(32).fill(0x01),
      clientKemPublicKey: new Uint8Array(8).fill(0x02),
      sessionId: "0123456789abcdef0123456789abcdef",
      serverNonce: new Uint8Array(32).fill(0x03),
      kemEncapsulation: new Uint8Array(8).fill(0x04),
      kemCiphertext: new Uint8Array(8).fill(0x05),
      pairingRequired: true
    });
    expect(bytesToHex(transcriptHash)).toBe(
      "5a82da49d067a4e809062a2023ab3b370229db1cd7bab4cf263e6850d415ee56"
    );
    const { c2sKey, sasCode } = deriveChannelKeys(
      new Uint8Array(32).fill(0x11),
      new Uint8Array(32).fill(0x22),
      transcriptHash
    );
    expect(bytesToHex(c2sKey)).toBe("3a680afc4641283d8f6104517baa48188748d456d1cddd67756b5cf43345270f");
    expect(sasCode).toBe("489693");
  });

  it("tells the user to update both sides when an older agent rejects the hello", () => {
    const { pending } = PendingNmhClientHandshake.initiate("chrome-extension://abcdefghijklmnopabcdefghijklmnop/");
    expect(() =>
      pending.complete({
        type: "error",
        code: "internal",
        message: "JSON error: missing field `client_nonce_b64`"
      })
    ).toThrow(/update dern-agent and the browser extension together/);
  });

  it("gives a relay that swaps the X-Wing key different codes on each side", () => {
    const origin = "chrome-extension://abcdefghijklmnopabcdefghijklmnop/";
    const server = new MockAgentNmhServer(false);
    const { pending, hello } = PendingNmhClientHandshake.initiate(origin);
    if (hello.type !== "hello") throw new Error("expected hello");

    // The relay forwards the commitment unchanged but swaps in its own key.
    const relaySeed = randomBytes(32);
    const relayPublicKey = ml_kem768_x25519.keygen(relaySeed).publicKey;
    const serverHello = server.acceptHello({
      ...hello,
      client_kem_pub_b64: base64StdEncode(relayPublicKey)
    });
    if (serverHello.type !== "serverHello") throw new Error("expected serverHello");

    // It opens the session secret and seals it again to the extension's key
    // under the same AAD, which it can compute from public values.
    const aad = new DernTranscript("dern/v2/nmh-handshake-aad")
      .appendU64("version", 2)
      .appendStr("origin", origin)
      .appendStr("session_id", serverHello.session_id)
      .append("client_nonce_commitment", base64StdDecode(hello.client_nonce_commitment_b64))
      .append("server_nonce", base64StdDecode(serverHello.server_nonce_b64))
      .toBytes();
    const info = new TextEncoder().encode("dern/v1/nmh-handshake");
    const payload = kemDemOpen(
      relaySeed,
      info,
      aad,
      base64StdDecode(serverHello.kem_enc_b64),
      base64StdDecode(serverHello.kem_ct_b64)
    );
    const resealed = kemDemSeal(base64StdDecode(hello.client_kem_pub_b64), info, aad, payload);
    const { session, reveal } = pending.complete({
      ...serverHello,
      kem_enc_b64: base64StdEncode(resealed.enc),
      kem_ct_b64: base64StdEncode(resealed.ct)
    });
    session.acceptNonceAcknowledgement(server.acceptReveal(reveal));

    expect(session.sasCode).not.toBe(server.sasCode);
    expect(() => server.openRequest(session.sealRequest({ op: "status" }))).toThrow();
  });

  it("serializes concurrent NmhClient requests cleanly without sequence desync and syncs lock state", async () => {
    const server = new MockAgentNmhServer(false);
    let unlocked = true;
    const msgListeners = new Set<(m: unknown) => void>();
    const discListeners = new Set<() => void>();

    const mockPort: NativePortLike = {
      name: "academy.rawkode.dern",
      postMessage(raw) {
        const msg = raw as NmhWireMessage;
        queueMicrotask(() => {
          let reply: NmhWireMessage;
          if (msg.type === "hello") {
            reply = server.acceptHello(msg);
          } else if (msg.type === "revealNonce") {
            reply = server.acceptReveal(msg);
          } else if (msg.type === "encrypted") {
            const req = server.openRequest(msg);
            if (req.op === "status") {
              reply = server.sealResponse({
                status: "status",
                unlocked,
                activeDid: unlocked ? "did:plc:alice" : null,
                activeLabel: unlocked ? "Personal" : null,
                profileCount: 1,
                idleTtlSecs: 900,
                idleRemainingSecs: unlocked ? 850 : null,
                lastLockReason: unlocked ? null : "manual",
                pairedNmhSessions: 1,
                socketPath: "/tmp/dern.sock",
                version: "0.1.0"
              });
            } else if (req.op === "lock") {
              unlocked = false;
              reply = server.sealResponse({ status: "ok" });
            } else if (!unlocked) {
              reply = server.sealResponse({
                status: "error",
                code: "locked",
                message: "agent is locked"
              });
            } else {
              reply = server.sealResponse({ status: "vaults", vaults: [] });
            }
          } else {
            reply = { type: "error", code: "protocol", message: "unexpected" };
          }
          for (const cb of msgListeners) cb(reply);
        });
      },
      disconnect() {
        for (const cb of discListeners) cb();
      },
      onMessage: {
        addListener: (cb) => msgListeners.add(cb),
        removeListener: (cb) => msgListeners.delete(cb)
      },
      onDisconnect: {
        addListener: (cb) => discListeners.add(cb),
        removeListener: (cb) => discListeners.delete(cb)
      }
    };

    const client = new NmhClient({
      portFactory: () => mockPort,
      originResolver: () => server.origin
    });
    const st = await client.connect();
    expect(st.connected).toBe(true);
    expect(st.paired).toBe(true);
    expect(st.agentStatus?.unlocked).toBe(true);

    // Fire parallel calls: serial queue ensures strict 1..N monotonic sequences
    const [r1, r2, r3] = await Promise.all([
      client.call({ op: "listVaults" }),
      client.call({ op: "status" }),
      client.call({ op: "listVaults" })
    ]);
    expect(r1.status).toBe("vaults");
    expect(r2.status).toBe("status");
    expect(r3.status).toBe("vaults");

    await client.call({ op: "lock" });
    expect(client.getState().agentStatus?.unlocked).toBe(false);
    await expect(client.call({ op: "listVaults" })).rejects.toThrow(/locked/i);
  });
});
