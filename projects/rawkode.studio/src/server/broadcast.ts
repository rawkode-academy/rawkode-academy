import type { SendSubjectInput } from "notifications/src/contracts.js";
import type { StudioEnv, StudioUser } from "../env";
import type { StudioBroadcastSummary } from "../types";
import {
	buildCloudflareStreamPlaybackUrls,
	cloudflareStreamLiveInputIsConnected,
	createCloudflareStreamOutput,
	createCloudflareStreamRtmpsLiveInput,
	disableAllCloudflareStreamOutputs,
	getCloudflareStreamConfig,
	getCloudflareStreamLiveInput,
} from "./cloudflare-stream";
import { createProgramRenderToken } from "./crypto";
import { loadEnabledSessionDestinationTargets, type DestinationPlatform, type DestinationStatus } from "./destinations";
import {
	getRealtimeKitConfig,
	getRealtimeKitRecordingStatus,
	startRealtimeKitBroadcast,
	stopRealtimeKitBroadcast,
} from "./realtimekit";
import {
	claimStudioStreamNotification,
	getStudioSession,
	getStudioUserId,
	releaseStudioStreamNotificationClaim,
	userCanManageStudioSession,
	type StudioSessionRecord,
} from "./studio";
import { pushBroadcastStatusToRoom } from "./studio-room-do";

interface BroadcastRow {
	broadcast_id: string;
	cloudflare_live_input_id: string | null;
	created_at: number;
	dash_playback_url: string | null;
	ended_at: number | null;
	error_message: string | null;
	hls_playback_url: string | null;
	llhls_playback_url: string | null;
	realtimekit_recording_id: string | null;
	session_id: string;
	started_at: number | null;
	started_by_id: string;
	state: "starting" | "connecting" | "live" | "stopping" | "ended" | "failed";
	stream_environment: "prod" | "test";
	transport: "cloud-rtmps" | "whip";
	updated_at: number;
}

interface SessionDestStatusRow {
	destination_id: string;
	last_error: string | null;
	name: string;
	platform: DestinationPlatform;
	status: DestinationStatus | null;
}

export class StudioBroadcastError extends Error {
	constructor(
		readonly code:
			| "bad-request"
			| "broadcast-active"
			| "not-found"
			| "provider-failed"
			| "provider-not-configured"
			| "session-ended"
			| "storage-not-configured"
			| "unauthorized",
		message: string,
		readonly status: number,
	) {
		super(message);
		this.name = "StudioBroadcastError";
	}
}

function requireDb(env: StudioEnv): D1Database {
	if (!env.STUDIO_DB) {
		throw new StudioBroadcastError(
			"storage-not-configured",
			"STUDIO_DB binding is required for cloud broadcasting.",
			503,
		);
	}
	return env.STUDIO_DB;
}

async function requireSessionManager(
	env: StudioEnv,
	user: StudioUser,
	sessionId: string,
): Promise<StudioSessionRecord> {
	const session = await getStudioSession(env, sessionId);
	if (!session) throw new StudioBroadcastError("not-found", "Studio session not found.", 404);
	if (!(await userCanManageStudioSession(env, session, user))) {
		throw new StudioBroadcastError("unauthorized", "Studio session management access is required.", 403);
	}
	return session;
}

function combineRtmpsTarget(serverUrl: string, streamKey: string): string {
	const base = serverUrl.trim();
	const key = streamKey.trim();
	return base.endsWith("/") ? `${base}${key}` : `${base}/${key}`;
}

function buildStreamNotification(session: StudioSessionRecord): SendSubjectInput {
	const subject = session.contentVideoSlug ?? session.showId;
	return {
		subjectKey: `stream:${subject}`,
		title: `${session.title} is live`,
		body: "The stream has started on Rawkode Academy.",
		url: session.contentVideoSlug
			? `https://rawkode.academy/watch/${session.contentVideoSlug}`
			: "https://play.rawkode.academy/",
		tag: `stream:${subject}`,
		data: {
			cloudflareStreamLiveInputId: session.cloudflareStreamLiveInputId,
			studioSessionId: session.id,
			...(session.contentVideoId ? { videoId: session.contentVideoId } : {}),
			...(session.contentVideoSlug ? { videoSlug: session.contentVideoSlug } : {}),
		},
	};
}

async function loadBroadcastSummary(
	env: StudioEnv,
	sessionId: string,
): Promise<StudioBroadcastSummary> {
	const db = requireDb(env);
	const [row, dests] = await Promise.all([
		db.prepare(
			`SELECT * FROM studio_broadcasts
			  WHERE session_id = ?
			  ORDER BY created_at DESC LIMIT 1`,
		).bind(sessionId).first<BroadcastRow>(),
		db.prepare(
			`SELECT d.id AS destination_id, d.name, d.platform, sd.status, sd.last_error
			   FROM studio_destinations AS d
			   JOIN studio_session_destinations AS sd
			     ON sd.destination_id = d.id AND sd.session_id = ?
			  WHERE sd.enabled = 1
			  ORDER BY d.name ASC`,
		).bind(sessionId).all<SessionDestStatusRow>(),
	]);
	return {
		broadcastId: row?.broadcast_id ?? null,
		state: row?.state ?? "idle",
		startedAt: row?.started_at ?? null,
		hlsPlaybackUrl: row?.hls_playback_url ?? null,
		llhlsPlaybackUrl: row?.llhls_playback_url ?? null,
		dashPlaybackUrl: row?.dash_playback_url ?? null,
		errorMessage: row?.error_message ?? null,
		destinations: (dests.results ?? []).map((dest) => ({
			destinationId: dest.destination_id,
			name: dest.name,
			platform: dest.platform,
			status: dest.status ?? "idle",
			lastError: dest.last_error ?? null,
		})),
	};
}

async function notifyProdBroadcastIfNeeded(
	env: StudioEnv,
	session: StudioSessionRecord,
	broadcastId: string,
): Promise<void> {
	if (session.streamEnvironment !== "prod" || session.streamNotificationQueuedAt !== null) {
		return;
	}
	if (!env.STREAM_NOTIFICATIONS) return;
	const now = Math.floor(Date.now() / 1000);
	const claimed = await claimStudioStreamNotification(env, session.id, now, broadcastId);
	if (!claimed) return;
	try {
		await env.STREAM_NOTIFICATIONS.send(buildStreamNotification(session));
	} catch {
		await releaseStudioStreamNotificationClaim(env, session.id, now).catch(() => undefined);
	}
}

export async function startCloudBroadcast(
	env: StudioEnv,
	user: StudioUser,
	input: {
		destinationIds?: string[];
		origin: string;
		sessionId: string;
	},
): Promise<StudioBroadcastSummary> {
	const db = requireDb(env);
	const session = await requireSessionManager(env, user, input.sessionId);
	if (session.status === "complete") {
		throw new StudioBroadcastError("session-ended", "Studio session has ended.", 409);
	}
	if (!session.realtimeKitMeetingId) {
		throw new StudioBroadcastError(
			"provider-not-configured",
			"This session does not have a RealtimeKit meeting yet.",
			503,
		);
	}
	const [streamConfig, rtkConfig] = await Promise.all([
		getCloudflareStreamConfig(env),
		getRealtimeKitConfig(env),
	]);
	if (!streamConfig || !rtkConfig) {
		throw new StudioBroadcastError(
			"provider-not-configured",
			"Cloudflare Stream and RealtimeKit must be configured before going live.",
			503,
		);
	}

	const now = Math.floor(Date.now() / 1000);
	const broadcastId = `bcast-${crypto.randomUUID().slice(0, 12)}`;

	// Atomic single-active claim per session (and globally for prod).
	const claim = await db
		.prepare(
			`INSERT INTO studio_broadcasts (
				broadcast_id, session_id, stream_environment, transport, state,
				started_by_id, created_at, updated_at
			) VALUES (?, ?, ?, 'cloud-rtmps', 'starting', ?, ?, ?)`,
		)
		.bind(broadcastId, session.id, session.streamEnvironment, getStudioUserId(user), now, now)
		.run()
		.catch(() => null);

	if (!claim || (claim.meta?.changes ?? 0) !== 1) {
		throw new StudioBroadcastError(
			"broadcast-active",
			session.streamEnvironment === "prod"
				? "Another production broadcast is already starting or live."
				: "A broadcast is already active for this session.",
			409,
		);
	}

	let liveInputId: string | null = null;
	try {
		const liveInput = await createCloudflareStreamRtmpsLiveInput(streamConfig, {
			idempotencyKey: `studio-bcast-${broadcastId}`,
			name: session.title,
			sessionId: session.id,
			streamEnvironment: session.streamEnvironment,
		});
		if (!liveInput.uid || !liveInput.rtmps?.url || !liveInput.rtmps.streamKey) {
			throw new StudioBroadcastError(
				"provider-failed",
				"Cloudflare Stream did not return RTMPS ingest credentials.",
				502,
			);
		}
		liveInputId = liveInput.uid;
		const playback = buildCloudflareStreamPlaybackUrls(
			liveInput.uid,
			env.CLOUDFLARE_STREAM_CUSTOMER_SUBDOMAIN,
			liveInput.playback,
		);

		// Sync enabled destinations as Stream simulcast outputs.
		const targets = await loadEnabledSessionDestinationTargets(env, session.id, input.destinationIds);
		for (const target of targets) {
			try {
				const output = await createCloudflareStreamOutput(streamConfig, liveInput.uid, {
					enabled: true,
					streamKey: target.streamKey,
					url: target.rtmpUrl,
				});
				await db
					.prepare(
						`INSERT INTO studio_session_destinations (
							session_id, destination_id, enabled, cloudflare_output_uid, status, last_error, updated_at
						) VALUES (?, ?, 1, ?, 'starting', NULL, ?)
						ON CONFLICT(session_id, destination_id)
						DO UPDATE SET enabled = 1, cloudflare_output_uid = excluded.cloudflare_output_uid,
						              status = 'starting', last_error = NULL, updated_at = excluded.updated_at`,
					)
					.bind(session.id, target.destinationId, output.uid, now)
					.run();
			} catch (error) {
				await db
					.prepare(
						`INSERT INTO studio_session_destinations (
							session_id, destination_id, enabled, status, last_error, updated_at
						) VALUES (?, ?, 1, 'error', ?, ?)
						ON CONFLICT(session_id, destination_id)
						DO UPDATE SET status = 'error', last_error = excluded.last_error, updated_at = excluded.updated_at`,
					)
					.bind(
						session.id,
						target.destinationId,
						error instanceof Error ? error.message.slice(0, 200) : "Destination setup failed.",
						now,
					)
					.run();
			}
		}

		// Signed render token in path so RealtimeKit cleanly appends ?authToken=...&config=...
		const renderToken = await createProgramRenderToken(env, {
			broadcastId,
			sessionId: session.id,
			expiresAt: now + 60 * 60 * 12,
		});
		const programUrl = `${input.origin.replace(/\/+$/, "")}/studio/${encodeURIComponent(session.id)}/program/${encodeURIComponent(renderToken)}`;
		const rtmpUrl = combineRtmpsTarget(liveInput.rtmps.url, liveInput.rtmps.streamKey);

		const rtkBroadcast = await startRealtimeKitBroadcast(rtkConfig, {
			meetingId: session.realtimeKitMeetingId,
			programUrl,
			rtmpUrl,
			fileNamePrefix: `studio-${session.id}-${broadcastId}`,
			width: 1920,
			height: 1080,
		});

		await db
			.prepare(
				`UPDATE studio_broadcasts
				    SET state = 'connecting',
				        cloudflare_live_input_id = ?,
				        realtimekit_recording_id = ?,
				        hls_playback_url = ?,
				        llhls_playback_url = ?,
				        dash_playback_url = ?,
				        updated_at = ?
				  WHERE broadcast_id = ?`,
			)
			.bind(
				liveInput.uid,
				rtkBroadcast.id,
				playback.hlsPlaybackUrl,
				playback.llhlsPlaybackUrl,
				playback.dashPlaybackUrl,
				now,
				broadcastId,
			)
			.run();

		await db
			.prepare(
				`UPDATE studio_sessions
				    SET stream_status = 'starting',
				        stream_start_token = ?,
				        stream_heartbeat_at = ?,
				        cloudflare_stream_live_input_id = ?,
				        cloudflare_stream_playback_url = ?,
				        updated_at = ?
				  WHERE id = ?`,
			)
			.bind(
				broadcastId,
				now,
				liveInput.uid,
				playback.llhlsPlaybackUrl ?? playback.hlsPlaybackUrl,
				now,
				session.id,
			)
			.run();

		const summary = await loadBroadcastSummary(env, session.id);
		await pushBroadcastStatusToRoom(env, session.id, summary);
		return summary;
	} catch (error) {
		const message = error instanceof Error ? error.message.slice(0, 300) : "Broadcast failed to start.";
		if (liveInputId) {
			await disableAllCloudflareStreamOutputs(streamConfig, liveInputId).catch(() => undefined);
		}
		await db
			.prepare(
				`UPDATE studio_broadcasts
				    SET state = 'failed', error_message = ?, ended_at = ?, updated_at = ?
				  WHERE broadcast_id = ?`,
			)
			.bind(message, Math.floor(Date.now() / 1000), Math.floor(Date.now() / 1000), broadcastId)
			.run()
			.catch(() => undefined);
		await db
			.prepare(
				`UPDATE studio_sessions
				    SET stream_status = 'failed', updated_at = ?
				  WHERE id = ? AND stream_start_token = ?`,
			)
			.bind(Math.floor(Date.now() / 1000), session.id, broadcastId)
			.run()
			.catch(() => undefined);
		const summary = await loadBroadcastSummary(env, session.id).catch(() => null);
		if (summary) await pushBroadcastStatusToRoom(env, session.id, summary);
		throw error instanceof StudioBroadcastError
			? error
			: new StudioBroadcastError("provider-failed", message, 502);
	}
}

async function reconcileBroadcastRow(
	env: StudioEnv,
	row: BroadcastRow,
): Promise<StudioBroadcastSummary> {
	const db = requireDb(env);
	const now = Math.floor(Date.now() / 1000);
	if (
		(row.state !== "connecting" && row.state !== "live") ||
		!row.cloudflare_live_input_id
	) {
		return loadBroadcastSummary(env, row.session_id);
	}

	const [streamConfig, rtkConfig] = await Promise.all([
		getCloudflareStreamConfig(env),
		getRealtimeKitConfig(env),
	]);
	if (!streamConfig) {
		return loadBroadcastSummary(env, row.session_id);
	}

	let connected = false;
	try {
		const liveInput = await getCloudflareStreamLiveInput(streamConfig, row.cloudflare_live_input_id);
		connected = cloudflareStreamLiveInputIsConnected(liveInput);
	} catch {
		return loadBroadcastSummary(env, row.session_id);
	}

	let recordingTerminal: string | null = null;
	if (rtkConfig && row.realtimekit_recording_id) {
		const rec = await getRealtimeKitRecordingStatus(rtkConfig, row.realtimekit_recording_id).catch(() => null);
		if (rec && ["STOPPED", "UPLOADED", "ABORTED", "ERRORED"].includes(rec.status.toUpperCase())) {
			recordingTerminal = rec.status.toUpperCase();
		}
	}

	if (recordingTerminal && !connected) {
		const nextState = recordingTerminal === "ERRORED" || recordingTerminal === "ABORTED" ? "failed" : "ended";
		await db
			.prepare(
				`UPDATE studio_broadcasts
				    SET state = ?, ended_at = ?, error_message = ?, updated_at = ?
				  WHERE broadcast_id = ?`,
			)
			.bind(
				nextState,
				now,
				nextState === "failed" ? `Cloud compositor stopped (${recordingTerminal}).` : null,
				now,
				row.broadcast_id,
			)
			.run();
		await db
			.prepare(
				`UPDATE studio_sessions
				    SET stream_status = ?, stream_ended_at = ?, updated_at = ?
				  WHERE id = ? AND stream_start_token = ?`,
			)
			.bind(nextState, now, now, row.session_id, row.broadcast_id)
			.run();
		await disableAllCloudflareStreamOutputs(streamConfig, row.cloudflare_live_input_id).catch(() => undefined);
	} else if (connected) {
		const playbackUrl = row.llhls_playback_url ?? row.hls_playback_url;
		if (row.state === "connecting") {
			await db
				.prepare(
					`UPDATE studio_broadcasts
					    SET state = 'live', started_at = COALESCE(started_at, ?), updated_at = ?
					  WHERE broadcast_id = ?`,
				)
				.bind(now, now, row.broadcast_id)
				.run();
			await db
				.prepare(
					`UPDATE studio_session_destinations
					    SET status = 'live', updated_at = ?
					  WHERE session_id = ? AND enabled = 1 AND status = 'starting'`,
				)
				.bind(now, row.session_id)
				.run();
		}
		// Keep session heartbeat alive even when producer browsers are closed.
		await db
			.prepare(
				`UPDATE studio_sessions
				    SET status = CASE WHEN ? = 'prod' THEN 'live' ELSE status END,
				        stream_status = 'live',
				        stream_started_at = COALESCE(stream_started_at, ?),
				        stream_heartbeat_at = ?,
				        cloudflare_stream_playback_url = COALESCE(?, cloudflare_stream_playback_url),
				        updated_at = ?
				  WHERE id = ? AND stream_start_token = ?`,
			)
			.bind(row.stream_environment, now, now, playbackUrl, now, row.session_id, row.broadcast_id)
			.run();

		if (row.stream_environment === "prod" && row.state === "connecting") {
			const session = await getStudioSession(env, row.session_id);
			if (session) await notifyProdBroadcastIfNeeded(env, session, row.broadcast_id);
		}
	}

	const summary = await loadBroadcastSummary(env, row.session_id);
	await pushBroadcastStatusToRoom(env, row.session_id, summary);
	return summary;
}

export async function getCloudBroadcastStatus(
	env: StudioEnv,
	user: StudioUser,
	sessionId: string,
): Promise<StudioBroadcastSummary> {
	await requireSessionManager(env, user, sessionId);
	const db = requireDb(env);
	const row = await db
		.prepare(
			`SELECT * FROM studio_broadcasts
			  WHERE session_id = ?
			  ORDER BY created_at DESC LIMIT 1`,
		)
		.bind(sessionId)
		.first<BroadcastRow>();
	if (!row) return loadBroadcastSummary(env, sessionId);
	if (row.state === "connecting" || row.state === "live") {
		return reconcileBroadcastRow(env, row);
	}
	return loadBroadcastSummary(env, sessionId);
}

export async function stopCloudBroadcast(
	env: StudioEnv,
	user: StudioUser,
	sessionId: string,
): Promise<StudioBroadcastSummary> {
	const db = requireDb(env);
	await requireSessionManager(env, user, sessionId);
	const row = await db
		.prepare(
			`SELECT * FROM studio_broadcasts
			  WHERE session_id = ? AND state IN ('starting', 'connecting', 'live', 'stopping')
			  ORDER BY created_at DESC LIMIT 1`,
		)
		.bind(sessionId)
		.first<BroadcastRow>();
	if (!row) {
		return loadBroadcastSummary(env, sessionId);
	}

	const now = Math.floor(Date.now() / 1000);
	await db
		.prepare("UPDATE studio_broadcasts SET state = 'stopping', updated_at = ? WHERE broadcast_id = ?")
		.bind(now, row.broadcast_id)
		.run();

	const [streamConfig, rtkConfig] = await Promise.all([
		getCloudflareStreamConfig(env),
		getRealtimeKitConfig(env),
	]);
	if (rtkConfig && row.realtimekit_recording_id) {
		await stopRealtimeKitBroadcast(rtkConfig, row.realtimekit_recording_id).catch(() => undefined);
	}
	if (streamConfig && row.cloudflare_live_input_id) {
		await disableAllCloudflareStreamOutputs(streamConfig, row.cloudflare_live_input_id).catch(() => undefined);
	}

	await db
		.prepare(
			`UPDATE studio_broadcasts
			    SET state = 'ended', ended_at = ?, updated_at = ?
			  WHERE broadcast_id = ?`,
		)
		.bind(now, now, row.broadcast_id)
		.run();
	await db
		.prepare(
			`UPDATE studio_session_destinations
			    SET status = 'stopped', updated_at = ?
			  WHERE session_id = ? AND status IN ('starting', 'live')`,
		)
		.bind(now, sessionId)
		.run();
	await db
		.prepare(
			`UPDATE studio_sessions
			    SET status = CASE WHEN status = 'live' THEN 'scheduled' ELSE status END,
			        stream_status = 'ended',
			        stream_ended_at = ?,
			        updated_at = ?
			  WHERE id = ? AND stream_start_token = ?`,
		)
		.bind(now, now, sessionId, row.broadcast_id)
		.run();

	const summary = await loadBroadcastSummary(env, sessionId);
	await pushBroadcastStatusToRoom(env, sessionId, summary);
	return summary;
}

/** Runs on the 1-minute Worker cron to keep live cloud broadcasts healthy & fresh. */
export async function reconcileActiveCloudBroadcasts(env: StudioEnv): Promise<number> {
	if (!env.STUDIO_DB) return 0;
	const { results = [] } = await env.STUDIO_DB
		.prepare(
			`SELECT * FROM studio_broadcasts
			  WHERE state IN ('connecting', 'live')
			  ORDER BY updated_at ASC LIMIT 20`,
		)
		.all<BroadcastRow>();
	for (const row of results) {
		await reconcileBroadcastRow(env, row).catch(() => undefined);
	}
	return results.length;
}
