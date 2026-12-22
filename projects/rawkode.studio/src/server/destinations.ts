import type { StudioEnv, StudioUser } from "../env";
import {
	createCloudflareStreamOutput,
	getCloudflareStreamConfig,
	setCloudflareStreamOutputEnabled,
} from "./cloudflare-stream";
import { decryptStreamKey, encryptStreamKey } from "./crypto";
import { validateOutputTarget } from "./stream-outputs";
import {
	getStudioSession,
	getStudioUserId,
	userCanManageStudioSession,
	userIsConfiguredStudioOperator,
} from "./studio";

export type DestinationPlatform = "youtube" | "twitch" | "linkedin" | "x" | "custom";
export type DestinationStatus = "idle" | "starting" | "live" | "error" | "stopped";

export const PLATFORM_RTMP_DEFAULTS: Record<DestinationPlatform, { label: string; rtmpUrl: string }> = {
	youtube: { label: "YouTube", rtmpUrl: "rtmps://a.rtmp.youtube.com/live2" },
	twitch: { label: "Twitch", rtmpUrl: "rtmps://ingest.global-contribute.live-video.net/app" },
	linkedin: { label: "LinkedIn Live", rtmpUrl: "" },
	x: { label: "X / Twitter", rtmpUrl: "" },
	custom: { label: "Custom RTMP", rtmpUrl: "" },
};

const VALID_PLATFORMS = new Set<DestinationPlatform>(["youtube", "twitch", "linkedin", "x", "custom"]);

export interface StudioDestinationView {
	createdAt: number;
	defaultEnabled: boolean;
	id: string;
	name: string;
	platform: DestinationPlatform;
	rtmpUrl: string;
	updatedAt: number;
}

export interface StudioSessionDestinationView {
	cloudflareOutputUid: string | null;
	destinationId: string;
	enabled: boolean;
	lastError: string | null;
	name: string;
	platform: DestinationPlatform;
	rtmpUrl: string;
	status: DestinationStatus;
}

interface DestinationRow {
	created_at: number;
	created_by_id: string;
	default_enabled: number;
	id: string;
	name: string;
	platform: DestinationPlatform;
	rtmp_url: string;
	stream_key_encrypted: string;
	stream_key_iv: string;
	updated_at: number;
}

interface SessionDestinationJoinRow {
	cloudflare_output_uid: string | null;
	default_enabled: number;
	destination_id: string;
	enabled: number | null;
	last_error: string | null;
	name: string;
	platform: DestinationPlatform;
	rtmp_url: string;
	status: DestinationStatus | null;
	stream_key_encrypted: string;
	stream_key_iv: string;
}

export class StudioDestinationError extends Error {
	constructor(
		readonly code:
			| "bad-request"
			| "not-found"
			| "storage-not-configured"
			| "unauthorized",
		message: string,
		readonly status: number,
	) {
		super(message);
		this.name = "StudioDestinationError";
	}
}

function requireDb(env: StudioEnv): D1Database {
	if (!env.STUDIO_DB) {
		throw new StudioDestinationError(
			"storage-not-configured",
			"STUDIO_DB binding is required for saved destinations.",
			503,
		);
	}
	return env.STUDIO_DB;
}

function normalizePlatform(value: unknown): DestinationPlatform {
	if (typeof value === "string" && VALID_PLATFORMS.has(value as DestinationPlatform)) {
		return value as DestinationPlatform;
	}
	throw new StudioDestinationError("bad-request", "Unsupported destination platform.", 400);
}

function normalizeName(value: unknown): string {
	if (typeof value !== "string") {
		throw new StudioDestinationError("bad-request", "Destination name is required.", 400);
	}
	const trimmed = value.trim().slice(0, 120);
	if (!trimmed) {
		throw new StudioDestinationError("bad-request", "Destination name is required.", 400);
	}
	return trimmed;
}

function sanitizeDisplayUrl(rawUrl: string): string {
	try {
		const url = new URL(rawUrl);
		return `${url.protocol}//${url.hostname}${url.port ? `:${url.port}` : ""}${url.pathname === "/" ? "" : url.pathname}`;
	} catch {
		return rawUrl;
	}
}

function rowToView(row: DestinationRow): StudioDestinationView {
	return {
		id: row.id,
		name: row.name,
		platform: row.platform,
		rtmpUrl: sanitizeDisplayUrl(row.rtmp_url),
		defaultEnabled: row.default_enabled === 1,
		createdAt: row.created_at,
		updatedAt: row.updated_at,
	};
}

function requireOperator(env: StudioEnv, user: StudioUser): void {
	if (!userIsConfiguredStudioOperator(env, user)) {
		throw new StudioDestinationError(
			"unauthorized",
			"Studio operator access is required to manage saved destinations.",
			403,
		);
	}
}

export async function listStudioDestinations(
	env: StudioEnv,
	user: StudioUser,
): Promise<StudioDestinationView[]> {
	requireOperator(env, user);
	const db = requireDb(env);
	const { results = [] } = await db
		.prepare(
			`SELECT id, name, platform, rtmp_url, default_enabled, created_by_id, created_at, updated_at
			   FROM studio_destinations
			  ORDER BY name ASC, created_at ASC`,
		)
		.all<DestinationRow>();
	return results.map(rowToView);
}

export async function createStudioDestination(
	env: StudioEnv,
	user: StudioUser,
	input: {
		defaultEnabled?: unknown;
		name: unknown;
		platform: unknown;
		rtmpUrl: unknown;
		streamKey: unknown;
	},
): Promise<StudioDestinationView> {
	requireOperator(env, user);
	const name = normalizeName(input.name);
	const platform = normalizePlatform(input.platform);
	let target: { streamKey: string; url: string };
	try {
		target = validateOutputTarget(input.rtmpUrl, input.streamKey);
	} catch (error) {
		throw new StudioDestinationError(
			"bad-request",
			error instanceof Error ? error.message : "Invalid destination URL or stream key.",
			400,
		);
	}
	const encrypted = await encryptStreamKey(env, target.streamKey);
	const id = `dest-${crypto.randomUUID().slice(0, 12)}`;
	const now = Math.floor(Date.now() / 1000);
	const defaultEnabled = input.defaultEnabled === true ? 1 : 0;
	const db = requireDb(env);
	await db
		.prepare(
			`INSERT INTO studio_destinations (
				id, name, platform, rtmp_url, stream_key_encrypted, stream_key_iv,
				default_enabled, created_by_id, created_at, updated_at
			) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
		)
		.bind(
			id,
			name,
			platform,
			target.url,
			encrypted.ciphertext,
			encrypted.iv,
			defaultEnabled,
			getStudioUserId(user),
			now,
			now,
		)
		.run();
	return {
		id,
		name,
		platform,
		rtmpUrl: sanitizeDisplayUrl(target.url),
		defaultEnabled: defaultEnabled === 1,
		createdAt: now,
		updatedAt: now,
	};
}

export async function updateStudioDestination(
	env: StudioEnv,
	user: StudioUser,
	input: {
		defaultEnabled?: unknown;
		id: unknown;
		name?: unknown;
		platform?: unknown;
		rtmpUrl?: unknown;
		streamKey?: unknown;
	},
): Promise<StudioDestinationView> {
	requireOperator(env, user);
	if (typeof input.id !== "string" || !input.id.trim()) {
		throw new StudioDestinationError("bad-request", "Destination id is required.", 400);
	}
	const db = requireDb(env);
	const existing = await db
		.prepare(
			`SELECT id, name, platform, rtmp_url, stream_key_encrypted, stream_key_iv,
			        default_enabled, created_by_id, created_at, updated_at
			   FROM studio_destinations WHERE id = ?`,
		)
		.bind(input.id)
		.first<DestinationRow>();
	if (!existing) {
		throw new StudioDestinationError("not-found", "Destination not found.", 404);
	}
	const name = input.name !== undefined ? normalizeName(input.name) : existing.name;
	const platform = input.platform !== undefined ? normalizePlatform(input.platform) : existing.platform;
	const defaultEnabled = typeof input.defaultEnabled === "boolean"
		? (input.defaultEnabled ? 1 : 0)
		: existing.default_enabled;
	let rtmpUrl = existing.rtmp_url;
	let encryptedCipher = existing.stream_key_encrypted;
	let encryptedIv = existing.stream_key_iv;

	if (input.rtmpUrl !== undefined || (typeof input.streamKey === "string" && input.streamKey.length > 0)) {
		const candidateUrl = input.rtmpUrl ?? existing.rtmp_url;
		const candidateKey = typeof input.streamKey === "string" && input.streamKey.length > 0
			? input.streamKey
			: await decryptStreamKey(env, existing.stream_key_encrypted, existing.stream_key_iv);
		let validated: { streamKey: string; url: string };
		try {
			validated = validateOutputTarget(candidateUrl, candidateKey);
		} catch (error) {
			throw new StudioDestinationError(
				"bad-request",
				error instanceof Error ? error.message : "Invalid destination URL or stream key.",
				400,
			);
		}
		rtmpUrl = validated.url;
		if (typeof input.streamKey === "string" && input.streamKey.length > 0) {
			const reencrypted = await encryptStreamKey(env, validated.streamKey);
			encryptedCipher = reencrypted.ciphertext;
			encryptedIv = reencrypted.iv;
		}
	}
	const now = Math.floor(Date.now() / 1000);
	await db
		.prepare(
			`UPDATE studio_destinations
			    SET name = ?, platform = ?, rtmp_url = ?, stream_key_encrypted = ?,
			        stream_key_iv = ?, default_enabled = ?, updated_at = ?
			  WHERE id = ?`,
		)
		.bind(name, platform, rtmpUrl, encryptedCipher, encryptedIv, defaultEnabled, now, existing.id)
		.run();
	return {
		id: existing.id,
		name,
		platform,
		rtmpUrl: sanitizeDisplayUrl(rtmpUrl),
		defaultEnabled: defaultEnabled === 1,
		createdAt: existing.created_at,
		updatedAt: now,
	};
}

export async function deleteStudioDestination(
	env: StudioEnv,
	user: StudioUser,
	id: unknown,
): Promise<void> {
	requireOperator(env, user);
	if (typeof id !== "string" || !id.trim()) {
		throw new StudioDestinationError("bad-request", "Destination id is required.", 400);
	}
	const db = requireDb(env);
	const result = await db
		.prepare("DELETE FROM studio_destinations WHERE id = ?")
		.bind(id)
		.run();
	if ((result.meta?.changes ?? 0) === 0) {
		throw new StudioDestinationError("not-found", "Destination not found.", 404);
	}
}

export async function listSessionDestinations(
	env: StudioEnv,
	user: StudioUser,
	sessionId: string,
): Promise<StudioSessionDestinationView[]> {
	const session = await getStudioSession(env, sessionId);
	if (!session) throw new StudioDestinationError("not-found", "Studio session not found.", 404);
	if (!(await userCanManageStudioSession(env, session, user))) {
		throw new StudioDestinationError("unauthorized", "Studio session management access is required.", 403);
	}
	const db = requireDb(env);
	const { results = [] } = await db
		.prepare(
			`SELECT d.id AS destination_id, d.name, d.platform, d.rtmp_url, d.default_enabled,
			        sd.enabled, sd.cloudflare_output_uid, sd.status, sd.last_error
			   FROM studio_destinations AS d
			   LEFT JOIN studio_session_destinations AS sd
			     ON sd.destination_id = d.id AND sd.session_id = ?
			  ORDER BY d.name ASC, d.created_at ASC`,
		)
		.bind(sessionId)
		.all<SessionDestinationJoinRow>();
	return results.map((row) => ({
		destinationId: row.destination_id,
		name: row.name,
		platform: row.platform,
		rtmpUrl: sanitizeDisplayUrl(row.rtmp_url),
		enabled: row.enabled !== null ? row.enabled === 1 : row.default_enabled === 1,
		cloudflareOutputUid: row.cloudflare_output_uid ?? null,
		status: row.status ?? "idle",
		lastError: row.last_error ?? null,
	}));
}

export async function setSessionDestinationSelection(
	env: StudioEnv,
	user: StudioUser,
	input: {
		destinationId: unknown;
		enabled: unknown;
		sessionId: string;
	},
): Promise<StudioSessionDestinationView[]> {
	const session = await getStudioSession(env, input.sessionId);
	if (!session) throw new StudioDestinationError("not-found", "Studio session not found.", 404);
	if (!(await userCanManageStudioSession(env, session, user))) {
		throw new StudioDestinationError("unauthorized", "Studio session management access is required.", 403);
	}
	if (typeof input.destinationId !== "string" || !input.destinationId.trim()) {
		throw new StudioDestinationError("bad-request", "destinationId is required.", 400);
	}
	if (typeof input.enabled !== "boolean") {
		throw new StudioDestinationError("bad-request", "enabled must be a boolean.", 400);
	}
	const db = requireDb(env);
	const dest = await db
		.prepare(
			`SELECT id, rtmp_url, stream_key_encrypted, stream_key_iv
			   FROM studio_destinations WHERE id = ?`,
		)
		.bind(input.destinationId)
		.first<DestinationRow>();
	if (!dest) throw new StudioDestinationError("not-found", "Destination not found.", 404);

	const now = Math.floor(Date.now() / 1000);
	await db
		.prepare(
			`INSERT INTO studio_session_destinations (session_id, destination_id, enabled, status, updated_at)
			 VALUES (?, ?, ?, 'idle', ?)
			 ON CONFLICT(session_id, destination_id)
			 DO UPDATE SET enabled = excluded.enabled, updated_at = excluded.updated_at`,
		)
		.bind(input.sessionId, input.destinationId, input.enabled ? 1 : 0, now)
		.run();

	// If a cloud broadcast is currently active, push the toggle live to Cloudflare Stream.
	const activeBroadcast = await db
		.prepare(
			`SELECT cloudflare_live_input_id, state
			   FROM studio_broadcasts
			  WHERE session_id = ? AND state IN ('connecting', 'live')
			  ORDER BY created_at DESC LIMIT 1`,
		)
		.bind(input.sessionId)
		.first<{ cloudflare_live_input_id: string | null; state: string }>();

	if (activeBroadcast?.cloudflare_live_input_id) {
		const config = await getCloudflareStreamConfig(env);
		if (config) {
			const sd = await db
				.prepare(
					`SELECT cloudflare_output_uid FROM studio_session_destinations
					  WHERE session_id = ? AND destination_id = ?`,
				)
				.bind(input.sessionId, input.destinationId)
				.first<{ cloudflare_output_uid: string | null }>();
			try {
				if (sd?.cloudflare_output_uid) {
					await setCloudflareStreamOutputEnabled(
						config,
						activeBroadcast.cloudflare_live_input_id,
						sd.cloudflare_output_uid,
						input.enabled,
					);
					await db
						.prepare(
							`UPDATE studio_session_destinations
							    SET status = ?, last_error = NULL, updated_at = ?
							  WHERE session_id = ? AND destination_id = ?`,
						)
						.bind(input.enabled ? "live" : "stopped", now, input.sessionId, input.destinationId)
						.run();
				} else if (input.enabled) {
					const streamKey = await decryptStreamKey(env, dest.stream_key_encrypted, dest.stream_key_iv);
					const created = await createCloudflareStreamOutput(
						config,
						activeBroadcast.cloudflare_live_input_id,
						{ enabled: true, streamKey, url: dest.rtmp_url },
					);
					await db
						.prepare(
							`UPDATE studio_session_destinations
							    SET cloudflare_output_uid = ?, status = 'live', last_error = NULL, updated_at = ?
							  WHERE session_id = ? AND destination_id = ?`,
						)
						.bind(created.uid, now, input.sessionId, input.destinationId)
						.run();
				}
			} catch (error) {
				await db
					.prepare(
						`UPDATE studio_session_destinations
						    SET status = 'error', last_error = ?, updated_at = ?
						  WHERE session_id = ? AND destination_id = ?`,
					)
					.bind(
						error instanceof Error ? error.message.slice(0, 200) : "Output update failed.",
						now,
						input.sessionId,
						input.destinationId,
					)
					.run();
			}
		}
	}

	return listSessionDestinations(env, user, input.sessionId);
}

/** Internal helper returning decrypted targets strictly for server-side Stream output creation. */
export async function loadEnabledSessionDestinationTargets(
	env: StudioEnv,
	sessionId: string,
	overrideDestinationIds?: readonly string[],
): Promise<Array<{
	destinationId: string;
	name: string;
	platform: DestinationPlatform;
	rtmpUrl: string;
	streamKey: string;
}>> {
	const db = requireDb(env);
	const { results = [] } = await db
		.prepare(
			`SELECT d.id AS destination_id, d.name, d.platform, d.rtmp_url,
			        d.stream_key_encrypted, d.stream_key_iv, d.default_enabled,
			        sd.enabled, sd.cloudflare_output_uid, sd.status, sd.last_error
			   FROM studio_destinations AS d
			   LEFT JOIN studio_session_destinations AS sd
			     ON sd.destination_id = d.id AND sd.session_id = ?
			  ORDER BY d.name ASC, d.created_at ASC`,
		)
		.bind(sessionId)
		.all<SessionDestinationJoinRow>();

	const overrideSet = overrideDestinationIds ? new Set(overrideDestinationIds) : null;
	const selected = results.filter((row) =>
		overrideSet
			? overrideSet.has(row.destination_id)
			: (row.enabled !== null ? row.enabled === 1 : row.default_enabled === 1),
	);

	return Promise.all(
		selected.map(async (row) => ({
			destinationId: row.destination_id,
			name: row.name,
			platform: row.platform,
			rtmpUrl: row.rtmp_url,
			streamKey: await decryptStreamKey(env, row.stream_key_encrypted, row.stream_key_iv),
		})),
	);
}
