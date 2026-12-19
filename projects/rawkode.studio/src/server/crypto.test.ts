import { describe, expect, it } from "vitest";
import type { StudioEnv } from "../env";
import {
	createProgramRenderToken,
	decryptStreamKey,
	encryptStreamKey,
	StudioCryptoError,
	verifyProgramRenderToken,
} from "./crypto";

const env = {
	STUDIO_SECRETS_ENCRYPTION_KEY: "unit-test-master-secret-key-material",
} as StudioEnv;

describe("Studio crypto helpers", () => {
	it("round-trips destination stream keys with AES-GCM", async () => {
		const encrypted = await encryptStreamKey(env, "live_yt_secret_value_1234");
		expect(encrypted.ciphertext).not.toContain("live_yt_secret_value_1234");
		expect(encrypted.iv.length).toBeGreaterThan(8);
		await expect(decryptStreamKey(env, encrypted.ciphertext, encrypted.iv)).resolves.toBe(
			"live_yt_secret_value_1234",
		);
	});

	it("rejects tampered ciphertexts", async () => {
		const encrypted = await encryptStreamKey(env, "secret");
		await expect(decryptStreamKey(env, `A${encrypted.ciphertext.slice(1)}`, encrypted.iv)).rejects.toBeInstanceOf(
			StudioCryptoError,
		);
	});

	it("creates and verifies signed URL-safe programme render tokens", async () => {
		const token = await createProgramRenderToken(env, {
			broadcastId: "bcast-1",
			sessionId: "session-abc",
			expiresAt: 2_000,
		});
		expect(token).toMatch(/^[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+$/);
		await expect(verifyProgramRenderToken(env, token, "session-abc", 1_500)).resolves.toEqual({
			broadcastId: "bcast-1",
			sessionId: "session-abc",
			expiresAt: 2_000,
		});
		await expect(verifyProgramRenderToken(env, token, "other-session", 1_500)).resolves.toBeNull();
		await expect(verifyProgramRenderToken(env, token, "session-abc", 2_500)).resolves.toBeNull();
		await expect(verifyProgramRenderToken(env, `${token}x`, "session-abc", 1_500)).resolves.toBeNull();
	});
});
