import type { StudioEnv } from "../env";
import type { StreamEnvironment } from "./studio";

export interface CloudflareStreamConfig {
	accountId: string;
	apiToken: string;
}

export interface CloudflareStreamLiveInput {
	created?: string;
	enabled?: boolean;
	meta?: Record<string, unknown>;
	modified?: string;
	playback?: {
		dash?: string;
		hls?: string;
	};
	preferLowLatency?: boolean;
	rtmps?: {
		streamKey?: string;
		url?: string;
	};
	srt?: {
		passphrase?: string;
		streamId?: string;
		url?: string;
	};
	status?: string | {
		current?: {
			ingestProtocol?: string;
			state?: string;
		} | null;
		history?: unknown[];
	} | null;
	uid: string;
	webRTC?: {
		url?: string;
	};
	webRTCPlayback?: {
		url?: string;
	};
}

export interface CloudflareStreamOutputSummary {
	enabled: boolean;
	uid: string;
	url: string;
}

export interface CloudflareStreamPlaybackUrls {
	dashPlaybackUrl: string | null;
	hlsPlaybackUrl: string | null;
	llhlsPlaybackUrl: string | null;
}

interface CloudflareApiEnvelope<T> {
	errors?: Array<{ message?: string }>;
	result?: T;
	success?: boolean;
}

async function readSecretString(
	value: string | SecretsStoreSecret | undefined,
): Promise<string | null> {
	if (typeof value === "string") {
		const trimmed = value.trim();
		return trimmed.length > 0 ? trimmed : null;
	}
	const secret = await value?.get();
	if (typeof secret !== "string") return null;
	const trimmed = secret.trim();
	return trimmed.length > 0 ? trimmed : null;
}

export async function getCloudflareStreamConfig(
	env: StudioEnv,
): Promise<CloudflareStreamConfig | null> {
	const accountId = env.CLOUDFLARE_ACCOUNT_ID?.trim();
	const apiToken = await readSecretString(env.CLOUDFLARE_STREAM_API_TOKEN);
	if (!accountId || !apiToken) {
		return null;
	}
	return { accountId, apiToken };
}

export function cloudflareStreamLiveInputIsConnected(
	liveInput: Pick<CloudflareStreamLiveInput, "status">,
): boolean {
	const status = liveInput.status;
	const state = typeof status === "string" ? status : status?.current?.state;
	return state === "connected" || state === "reconnected";
}

export function createCloudflareStreamLiveInputBody(
	input: {
		contentVideoSlug: string | null;
		name: string;
		sessionId: string;
		streamEnvironment: StreamEnvironment;
	},
): string {
	return JSON.stringify({
		enabled: true,
		meta: {
			contentVideoSlug: input.contentVideoSlug,
			name: input.name,
			studioSessionId: input.sessionId,
			streamEnvironment: input.streamEnvironment,
		},
		recording: {
			hideLiveViewerCount: false,
			mode: "off",
			requireSignedURLs: false,
			timeoutSeconds: 0,
		},
	});
}

export async function createCloudflareStreamLiveInput(
	config: CloudflareStreamConfig,
	input: { body: string; idempotencyKey: string },
): Promise<CloudflareStreamLiveInput> {
	return await cloudflareStreamRequest<CloudflareStreamLiveInput>(
		config,
		"/stream/live_inputs",
		{
			method: "POST",
			headers: { "Idempotency-Key": input.idempotencyKey },
			body: input.body,
			signal: AbortSignal.timeout(10_000),
		},
	);
}

export async function deleteCloudflareStreamLiveInput(
	config: CloudflareStreamConfig,
	liveInputId: string,
	timeoutMs = 10_000,
): Promise<void> {
	const response = await fetch(
		`https://api.cloudflare.com/client/v4/accounts/${encodeURIComponent(config.accountId)}/stream/live_inputs/${encodeURIComponent(liveInputId)}`,
		{
			method: "DELETE",
			headers: { Authorization: `Bearer ${config.apiToken}` },
			signal: AbortSignal.timeout(timeoutMs),
		},
	);
	const body = await response.json().catch(() => null) as unknown;
	// Cloudflare documents an empty object. A provider probe also returned an
	// explicit success envelope; accept only that complete, error-free shape.
	const object = body && typeof body === "object" && !Array.isArray(body) ? body as Record<string, unknown> : null;
	const emptyObject = object !== null && Object.keys(object).length === 0;
	const successEnvelope = object !== null && Object.keys(object).length === 4 &&
		object.success === true && object.result === "" &&
		Array.isArray(object.errors) && object.errors.length === 0 &&
		Array.isArray(object.messages) && object.messages.length === 0;
	if (response.status !== 200 || (!emptyObject && !successEnvelope)) {
		throw new Error(`Cloudflare Stream input deletion was not confirmed (${response.status}).`);
	}
}

export async function getCloudflareStreamLiveInput(
	config: CloudflareStreamConfig,
	liveInputId: string,
): Promise<CloudflareStreamLiveInput> {
	return await cloudflareStreamRequest<CloudflareStreamLiveInput>(
		config,
		`/stream/live_inputs/${encodeURIComponent(liveInputId)}`,
		{ method: "GET" },
	);
}

export function buildCloudflareStreamPlaybackUrls(
	liveInputUid: string,
	customerSubdomain?: string | null,
	providerPlayback?: { dash?: string; hls?: string } | null,
): CloudflareStreamPlaybackUrls {
	const rawHls = providerPlayback?.hls?.trim() || null;
	const rawDash = providerPlayback?.dash?.trim() || null;
	if (rawHls) {
		const llhlsUrl = rawHls.includes("protocol=")
			? rawHls
			: `${rawHls}${rawHls.includes("?") ? "&" : "?"}protocol=llhls`;
		return {
			hlsPlaybackUrl: rawHls,
			llhlsPlaybackUrl: llhlsUrl,
			dashPlaybackUrl: rawDash,
		};
	}
	const host = customerSubdomain?.trim()
		? customerSubdomain.trim().replace(/^https?:\/\//, "").replace(/\/+$/, "")
		: "videodelivery.net";
	const encodedUid = encodeURIComponent(liveInputUid);
	const base = `https://${host}/${encodedUid}/manifest`;
	return {
		hlsPlaybackUrl: `${base}/video.m3u8`,
		llhlsPlaybackUrl: `${base}/video.m3u8?protocol=llhls`,
		dashPlaybackUrl: `${base}/video.mpd`,
	};
}

export async function createCloudflareStreamRtmpsLiveInput(
	config: CloudflareStreamConfig,
	input: {
		idempotencyKey?: string;
		name: string;
		sessionId: string;
		streamEnvironment: StreamEnvironment;
	},
): Promise<CloudflareStreamLiveInput> {
	return await cloudflareStreamRequest<CloudflareStreamLiveInput>(
		config,
		"/stream/live_inputs",
		{
			method: "POST",
			headers: input.idempotencyKey ? { "Idempotency-Key": input.idempotencyKey } : undefined,
			body: JSON.stringify({
				enabled: true,
				preferLowLatency: true,
				meta: {
					name: input.name,
					studioPurpose: "cloud-broadcast",
					studioSessionId: input.sessionId,
					streamEnvironment: input.streamEnvironment,
				},
				recording: {
					mode: "off",
					requireSignedURLs: false,
				},
			}),
			signal: AbortSignal.timeout(10_000),
		},
	);
}

export async function listCloudflareStreamOutputs(
	config: CloudflareStreamConfig,
	liveInputId: string,
): Promise<CloudflareStreamOutputSummary[]> {
	const result = await cloudflareStreamRequest<Array<{ enabled?: boolean; uid?: string; url?: string }>>(
		config,
		`/stream/live_inputs/${encodeURIComponent(liveInputId)}/outputs`,
		{ method: "GET", signal: AbortSignal.timeout(10_000) },
	);
	if (!Array.isArray(result)) return [];
	return result.flatMap((output) => {
		if (!output.uid || !output.url) return [];
		try {
			const parsed = new URL(output.url);
			const displayUrl = `${parsed.protocol}//${parsed.hostname}${parsed.port ? `:${parsed.port}` : ""}`;
			return [{ enabled: output.enabled === true, uid: output.uid, url: displayUrl }];
		} catch {
			return [];
		}
	});
}

export async function createCloudflareStreamOutput(
	config: CloudflareStreamConfig,
	liveInputId: string,
	input: { enabled: boolean; streamKey: string; url: string },
): Promise<CloudflareStreamOutputSummary> {
	const response = await fetch(
		`https://api.cloudflare.com/client/v4/accounts/${encodeURIComponent(config.accountId)}/stream/live_inputs/${encodeURIComponent(liveInputId)}/outputs`,
		{
			method: "POST",
			headers: {
				"Content-Type": "application/json",
				Authorization: `Bearer ${config.apiToken}`,
			},
			body: JSON.stringify({
				enabled: input.enabled,
				streamKey: input.streamKey,
				url: input.url,
			}),
			signal: AbortSignal.timeout(10_000),
		},
	);
	const envelope = await response.json().catch(() => null) as CloudflareApiEnvelope<{
		enabled?: boolean;
		uid?: string;
		url?: string;
	}> | null;
	if (!response.ok || envelope?.success === false || !envelope?.result?.uid) {
		throw new Error(`Cloudflare Stream output creation failed (HTTP ${response.status}).`);
	}
	const parsed = new URL(input.url);
	return {
		enabled: envelope.result.enabled === true,
		uid: envelope.result.uid,
		url: `${parsed.protocol}//${parsed.hostname}${parsed.port ? `:${parsed.port}` : ""}`,
	};
}

export async function setCloudflareStreamOutputEnabled(
	config: CloudflareStreamConfig,
	liveInputId: string,
	outputId: string,
	enabled: boolean,
): Promise<void> {
	await cloudflareStreamRequest(
		config,
		`/stream/live_inputs/${encodeURIComponent(liveInputId)}/outputs/${encodeURIComponent(outputId)}`,
		{
			method: "PUT",
			body: JSON.stringify({ enabled }),
			signal: AbortSignal.timeout(10_000),
		},
	);
}

export async function disableAllCloudflareStreamOutputs(
	config: CloudflareStreamConfig,
	liveInputId: string,
): Promise<void> {
	const outputs = await listCloudflareStreamOutputs(config, liveInputId).catch(() => []);
	await Promise.all(
		outputs
			.filter((output) => output.enabled)
			.map((output) =>
				setCloudflareStreamOutputEnabled(config, liveInputId, output.uid, false).catch(() => undefined),
			),
	);
}

async function cloudflareStreamRequest<T>(
	config: CloudflareStreamConfig,
	pathname: string,
	init: RequestInit,
): Promise<T> {
	const response = await fetch(
		`https://api.cloudflare.com/client/v4/accounts/${encodeURIComponent(config.accountId)}${pathname}`,
		{
			...init,
			headers: {
				"Content-Type": "application/json",
				Authorization: `Bearer ${config.apiToken}`,
				...init.headers,
			},
		},
	);
	const envelope = await response.json().catch(() => null) as
		| CloudflareApiEnvelope<T>
		| null;

	if (!response.ok || envelope?.success === false || !envelope?.result) {
		const message =
			envelope?.errors?.map((error) => error.message).filter(Boolean).join("; ") ||
			`Cloudflare Stream request failed with ${response.status}`;
		throw new Error(message);
	}

	return envelope.result;
}
