/**
 * Phase 0 live provider verification spike.
 *
 * Usage:
 *   cuenv exec --env production -- bun run spike:broadcast
 *
 * Optional env overrides:
 *   SPIKE_PROGRAM_URL=https://rawkode.studio/studio/<id>/program/<token>
 *   SPIKE_POLL_SECONDS=45
 *   CLOUDFLARE_ACCOUNT_ID=...
 *   CLOUDFLARE_STREAM_API_TOKEN=... (or CLOUDFLARE_API_TOKEN)
 *   REALTIMEKIT_API_TOKEN=... (or CLOUDFLARE_API_TOKEN)
 *   REALTIMEKIT_APP_ID=...
 *
 * Security: never logs stream keys, RTMPS ingest credentials, or API tokens.
 */
import {
	buildSpikeLiveInputBody,
	buildSpikeRecordingPayload,
	summarizeLiveInputStatus,
} from "./spike-cloud-broadcast-helpers";

const accountId = (process.env.CLOUDFLARE_ACCOUNT_ID ?? "0aeb879de8e3cdde5fb3d413025222ce").trim();
const streamToken = (process.env.CLOUDFLARE_STREAM_API_TOKEN ?? process.env.CLOUDFLARE_API_TOKEN ?? "").trim();
const rtkToken = (process.env.REALTIMEKIT_API_TOKEN ?? process.env.CLOUDFLARE_API_TOKEN ?? "").trim();
const rtkAppId = (process.env.REALTIMEKIT_APP_ID ?? "").trim();
const programUrl = (process.env.SPIKE_PROGRAM_URL ?? "https://rawkode.studio/").trim();
const pollSeconds = Math.max(5, Math.min(180, Number(process.env.SPIKE_POLL_SECONDS ?? 45) || 45));

interface ApiEnvelope<T> {
	data?: T;
	errors?: Array<{ code?: number | string; message?: string }>;
	result?: T;
	success?: boolean;
}

async function cfRequest<T>(token: string, path: string, init: RequestInit): Promise<T> {
	const response = await fetch(`https://api.cloudflare.com/client/v4/accounts/${encodeURIComponent(accountId)}${path}`, {
		...init,
		headers: {
			Authorization: `Bearer ${token}`,
			"Content-Type": "application/json",
			...(init.headers ?? {}),
		},
	});
	const body = (await response.json().catch(() => null)) as ApiEnvelope<T> | null;
	if (!response.ok || body?.success === false) {
		const codes = (body?.errors ?? [])
			.map((error) => (error.code !== undefined ? String(error.code) : ""))
			.filter(Boolean)
			.join(",");
		throw new Error(`Cloudflare API ${init.method ?? "GET"} ${path} failed (HTTP ${response.status}${codes ? `; codes=${codes}` : ""})`);
	}
	const value = body?.result ?? body?.data;
	if (value === undefined) {
		throw new Error(`Cloudflare API ${path} returned an empty envelope.`);
	}
	return value;
}

async function sleep(ms: number): Promise<void> {
	await new Promise((resolve) => setTimeout(resolve, ms));
}

async function main(): Promise<void> {
	if (!streamToken || !rtkToken) {
		throw new Error("CLOUDFLARE_STREAM_API_TOKEN / REALTIMEKIT_API_TOKEN (or CLOUDFLARE_API_TOKEN) are required.");
	}

	let resolvedAppId = rtkAppId;
	if (!resolvedAppId) {
		const apps = await cfRequest<Array<{ id?: string }>>(rtkToken, "/realtime/kit/apps?per_page=10", { method: "GET" });
		resolvedAppId = apps.find((app) => typeof app.id === "string" && app.id)?.id ?? "";
		if (!resolvedAppId) {
			throw new Error("No RealtimeKit app found; set REALTIMEKIT_APP_ID explicitly.");
		}
	}

	let liveInputId: string | undefined;
	let meetingId: string | undefined;
	let recordingId: string | undefined;

	try {
		console.log("1/4 Creating temporary Cloudflare Stream RTMPS live input (preferLowLatency: true)...");
		const liveInput = await cfRequest<{
			uid?: string;
			preferLowLatency?: boolean;
			rtmps?: { url?: string; streamKey?: string };
			webRTCPlayback?: { url?: string };
			playback?: { hls?: string; dash?: string };
		}>(streamToken, "/stream/live_inputs", {
			method: "POST",
			body: JSON.stringify(buildSpikeLiveInputBody()),
		});
		if (!liveInput.uid || !liveInput.rtmps?.url || !liveInput.rtmps.streamKey) {
			throw new Error("Cloudflare Stream did not return uid and RTMPS ingest fields.");
		}
		liveInputId = liveInput.uid;
		console.log(JSON.stringify({
			step: "live-input-created",
			liveInputId,
			preferLowLatency: liveInput.preferLowLatency ?? null,
			hasRtmpsUrl: Boolean(liveInput.rtmps.url),
			hasRtmpsStreamKey: Boolean(liveInput.rtmps.streamKey),
			hasPlaybackHlsField: Boolean(liveInput.playback?.hls),
			hasPlaybackDashField: Boolean(liveInput.playback?.dash),
		}));

		console.log("2/4 Creating temporary RealtimeKit meeting...");
		const meeting = await cfRequest<{ id?: string }>(
			rtkToken,
			`/realtime/kit/${encodeURIComponent(resolvedAppId)}/meetings`,
			{
				method: "POST",
				body: JSON.stringify({
					title: "Studio Broadcast Spike",
					record_on_start: false,
				}),
			},
		);
		if (!meeting.id) {
			throw new Error("RealtimeKit did not return a meeting ID.");
		}
		meetingId = meeting.id;
		console.log(JSON.stringify({ step: "meeting-created", meetingId }));

		console.log(`3/4 Starting RealtimeKit recording with rtmp_out_config (url=${programUrl})...`);
		const startMs = Date.now();
		const recording = await cfRequest<{ id?: string; status?: string }>(
			rtkToken,
			`/realtime/kit/${encodeURIComponent(resolvedAppId)}/recordings`,
			{
				method: "POST",
				body: JSON.stringify(buildSpikeRecordingPayload({
					meetingId,
					programUrl,
					rtmpsServerUrl: liveInput.rtmps.url,
					rtmpsStreamKey: liveInput.rtmps.streamKey,
				})),
			},
		);
		if (!recording.id) {
			throw new Error("RealtimeKit did not return a recording ID.");
		}
		recordingId = recording.id;
		console.log(JSON.stringify({
			step: "recording-started",
			recordingId,
			initialStatus: recording.status ?? null,
		}));

		console.log(`4/4 Polling Stream ingest status for up to ${pollSeconds}s...`);
		let connectedAtMs: number | null = null;
		let llhlsIncompatible = false;
		const deadline = Date.now() + pollSeconds * 1000;
		while (Date.now() < deadline) {
			const [streamStatus, recStatus] = await Promise.all([
				cfRequest<unknown>(streamToken, `/stream/live_inputs/${encodeURIComponent(liveInputId)}`, { method: "GET" }),
				cfRequest<{ status?: string }>(
					rtkToken,
					`/realtime/kit/${encodeURIComponent(resolvedAppId)}/recordings/${encodeURIComponent(recordingId)}`,
					{ method: "GET" },
				).catch(() => ({ status: "lookup-failed" })),
			]);
			const summary = summarizeLiveInputStatus(streamStatus);
			if (summary.llhlsIncompatible) llhlsIncompatible = true;
			const elapsedSec = ((Date.now() - startMs) / 1000).toFixed(1);
			console.log(JSON.stringify({
				step: "poll",
				elapsedSec: Number(elapsedSec),
				streamState: summary.state,
				ingestProtocol: summary.ingestProtocol,
				llhlsIncompatible: summary.llhlsIncompatible,
				recordingStatus: recStatus.status ?? null,
			}));
			if (summary.state === "connected" || summary.state === "reconnected") {
				connectedAtMs = Date.now();
				break;
			}
			await sleep(2000);
		}

		console.log(JSON.stringify({
			step: "summary",
			connected: connectedAtMs !== null,
			coldStartSeconds: connectedAtMs !== null ? Number(((connectedAtMs - startMs) / 1000).toFixed(1)) : null,
			llhlsIncompatible,
			recommendation: connectedAtMs === null
				? "Did not connect within timeout; check RTMPS TLS support or switch encoder adapter to Cloudflare Container."
				: llhlsIncompatible
					? "Connected, but LL-HLS rejected B-frames; use standard HLS or switch encoder adapter to Cloudflare Container (FFmpeg -bf 0)."
					: "Passed: RealtimeKit custom recording app connected to Cloudflare Stream RTMPS with LL-HLS enabled.",
		}));
	} finally {
		if (recordingId) {
			console.log("Cleaning up RealtimeKit recording...");
			await cfRequest(
				rtkToken,
				`/realtime/kit/${encodeURIComponent(resolvedAppId)}/recordings/${encodeURIComponent(recordingId)}`,
				{ method: "PUT", body: JSON.stringify({ action: "stop" }) },
			).catch((error) => console.warn("Recording stop warning:", error instanceof Error ? error.message : String(error)));
		}
		if (meetingId) {
			console.log("Disabling temporary RealtimeKit meeting...");
			await cfRequest(
				rtkToken,
				`/realtime/kit/${encodeURIComponent(resolvedAppId)}/meetings/${encodeURIComponent(meetingId)}`,
				{ method: "PATCH", body: JSON.stringify({ status: "INACTIVE" }) },
			).catch((error) => console.warn("Meeting disable warning:", error instanceof Error ? error.message : String(error)));
		}
		if (liveInputId) {
			console.log("Deleting temporary Cloudflare Stream live input...");
			await fetch(
				`https://api.cloudflare.com/client/v4/accounts/${encodeURIComponent(accountId)}/stream/live_inputs/${encodeURIComponent(liveInputId)}`,
				{ method: "DELETE", headers: { Authorization: `Bearer ${streamToken}` } },
			).catch((error) => console.warn("Live input delete warning:", error instanceof Error ? error.message : String(error)));
		}
	}
}

await main();
