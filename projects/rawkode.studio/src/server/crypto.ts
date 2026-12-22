import type { StudioEnv } from "../env";

const DEV_FALLBACK_KEY = "rawkode-studio-dev-only-encryption-key-v1";

export class StudioCryptoError extends Error {
	constructor(
		readonly code: "crypto-not-configured" | "invalid-token" | "decryption-failed",
		message: string,
		readonly status: number,
	) {
		super(message);
		this.name = "StudioCryptoError";
	}
}

export interface ProgramRenderTokenClaims {
	broadcastId: string;
	expiresAt: number;
	sessionId: string;
}

async function readSecretString(
	value: string | SecretsStoreSecret | undefined,
): Promise<string | null> {
	if (typeof value === "string") {
		const trimmed = value.trim();
		return trimmed.length > 0 ? trimmed : null;
	}
	if (
		typeof value === "object" &&
		value !== null &&
		"get" in value &&
		typeof value.get === "function"
	) {
		try {
			const secret = await value.get();
			if (typeof secret !== "string") return null;
			const trimmed = secret.trim();
			return trimmed.length > 0 ? trimmed : null;
		} catch {
			return null;
		}
	}
	return null;
}

async function resolveMasterSecret(env: StudioEnv): Promise<string> {
	const configured = await readSecretString(env.STUDIO_SECRETS_ENCRYPTION_KEY);
	if (configured) return configured;
	const devAllowed = typeof import.meta !== "undefined" && import.meta.env?.DEV === true;
	if (devAllowed) return DEV_FALLBACK_KEY;
	throw new StudioCryptoError(
		"crypto-not-configured",
		"STUDIO_SECRETS_ENCRYPTION_KEY is required in production.",
		503,
	);
}

async function deriveAesKey(secret: string): Promise<CryptoKey> {
	const digest = await crypto.subtle.digest(
		"SHA-256",
		new TextEncoder().encode(`rawkode-studio:aes-gcm:v1:${secret}`),
	);
	return crypto.subtle.importKey("raw", digest, { name: "AES-GCM" }, false, [
		"encrypt",
		"decrypt",
	]);
}

async function deriveHmacKey(secret: string): Promise<CryptoKey> {
	const digest = await crypto.subtle.digest(
		"SHA-256",
		new TextEncoder().encode(`rawkode-studio:hmac-render:v1:${secret}`),
	);
	return crypto.subtle.importKey(
		"raw",
		digest,
		{ name: "HMAC", hash: "SHA-256" },
		false,
		["sign", "verify"],
	);
}

function bytesToBase64Url(bytes: Uint8Array): string {
	let binary = "";
	for (const byte of bytes) {
		binary += String.fromCharCode(byte);
	}
	return btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

function base64UrlToBytes(encoded: string): Uint8Array<ArrayBuffer> {
	const padded = encoded.replace(/-/g, "+").replace(/_/g, "/");
	const padding = (4 - (padded.length % 4)) % 4;
	const binary = atob(padded + "=".repeat(padding));
	const buffer = new ArrayBuffer(binary.length);
	const bytes = new Uint8Array(buffer);
	for (let index = 0; index < binary.length; index += 1) {
		bytes[index] = binary.charCodeAt(index);
	}
	return bytes;
}

export async function encryptStreamKey(
	env: StudioEnv,
	plaintext: string,
): Promise<{ ciphertext: string; iv: string }> {
	const secret = await resolveMasterSecret(env);
	const key = await deriveAesKey(secret);
	const iv = crypto.getRandomValues(new Uint8Array(12));
	const encoded = new TextEncoder().encode(plaintext);
	const encrypted = new Uint8Array(
		await crypto.subtle.encrypt({ name: "AES-GCM", iv }, key, encoded),
	);
	return {
		ciphertext: bytesToBase64Url(encrypted),
		iv: bytesToBase64Url(iv),
	};
}

export async function decryptStreamKey(
	env: StudioEnv,
	ciphertext: string,
	iv: string,
): Promise<string> {
	try {
		const secret = await resolveMasterSecret(env);
		const key = await deriveAesKey(secret);
		const decrypted = await crypto.subtle.decrypt(
			{ name: "AES-GCM", iv: base64UrlToBytes(iv) },
			key,
			base64UrlToBytes(ciphertext),
		);
		return new TextDecoder().decode(decrypted);
	} catch (error) {
		if (error instanceof StudioCryptoError) throw error;
		throw new StudioCryptoError(
			"decryption-failed",
			"Stored destination stream key could not be decrypted.",
			500,
		);
	}
}

export async function createProgramRenderToken(
	env: StudioEnv,
	claims: ProgramRenderTokenClaims,
): Promise<string> {
	const secret = await resolveMasterSecret(env);
	const key = await deriveHmacKey(secret);
	const payload = bytesToBase64Url(
		new TextEncoder().encode(
			JSON.stringify({
				broadcastId: claims.broadcastId,
				expiresAt: claims.expiresAt,
				sessionId: claims.sessionId,
			}),
		),
	);
	const signature = new Uint8Array(
		await crypto.subtle.sign("HMAC", key, new TextEncoder().encode(payload)),
	);
	return `${payload}.${bytesToBase64Url(signature)}`;
}

export async function verifyProgramRenderToken(
	env: StudioEnv,
	token: string,
	expectedSessionId: string,
	nowSeconds = Math.floor(Date.now() / 1000),
): Promise<ProgramRenderTokenClaims | null> {
	if (!token || typeof token !== "string") return null;
	const parts = token.split(".");
	if (parts.length !== 2) return null;
	const [payload, signature] = parts;
	if (!payload || !signature) return null;
	try {
		const secret = await resolveMasterSecret(env);
		const key = await deriveHmacKey(secret);
		const valid = await crypto.subtle.verify(
			"HMAC",
			key,
			base64UrlToBytes(signature),
			new TextEncoder().encode(payload),
		);
		if (!valid) return null;
		const decoded = JSON.parse(
			new TextDecoder().decode(base64UrlToBytes(payload)),
		) as Partial<ProgramRenderTokenClaims>;
		if (
			typeof decoded.sessionId !== "string" ||
			typeof decoded.broadcastId !== "string" ||
			typeof decoded.expiresAt !== "number" ||
			!Number.isFinite(decoded.expiresAt)
		) {
			return null;
		}
		if (decoded.sessionId !== expectedSessionId) return null;
		if (decoded.expiresAt < nowSeconds) return null;
		return {
			broadcastId: decoded.broadcastId,
			expiresAt: decoded.expiresAt,
			sessionId: decoded.sessionId,
		};
	} catch {
		return null;
	}
}
