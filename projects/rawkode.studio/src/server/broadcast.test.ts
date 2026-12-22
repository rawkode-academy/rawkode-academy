import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { StudioEnv, StudioUser } from "../env";

const studioMocks = vi.hoisted(() => ({
	claimStudioStreamNotification: vi.fn(() => Promise.resolve(true)),
	getStudioSession: vi.fn(),
	getStudioUserId: vi.fn(() => "operator"),
	releaseStudioStreamNotificationClaim: vi.fn(() => Promise.resolve()),
	userCanManageStudioSession: vi.fn(() => Promise.resolve(true)),
}));

vi.mock("./studio", () => studioMocks);
vi.mock("./studio-room-do", () => ({
	pushBroadcastStatusToRoom: vi.fn(() => Promise.resolve()),
}));

import { getCloudBroadcastStatus, startCloudBroadcast, stopCloudBroadcast } from "./broadcast";

const user: StudioUser = {
	id: "operator",
	email: "op@rawkode.academy",
	name: "Operator",
	image: null,
	username: "operator",
};

const session = {
	id: "session-1",
	title: "Cloud Native Live",
	showId: "rawkode-live",
	status: "scheduled",
	streamEnvironment: "test",
	contentVideoId: null,
	contentVideoSlug: null,
	realtimeKitMeetingId: "mtg-123",
	cloudflareStreamLiveInputId: null,
	streamNotificationQueuedAt: null,
};

function createBroadcastDb() {
	let broadcast: Record<string, unknown> | null = null;
	const db = {
		prepare(sql: string) {
			return {
				bind(...values: unknown[]) {
					return {
						async run() {
							if (sql.includes("INSERT INTO studio_broadcasts")) {
								if (broadcast && ["starting", "connecting", "live", "stopping"].includes(String(broadcast.state))) {
									return { meta: { changes: 0 } };
								}
								broadcast = {
									broadcast_id: values[0],
									session_id: values[1],
									stream_environment: values[2],
									state: "starting",
									cloudflare_live_input_id: null,
									realtimekit_recording_id: null,
									hls_playback_url: null,
									llhls_playback_url: null,
									dash_playback_url: null,
									error_message: null,
									started_at: null,
								};
								return { meta: { changes: 1 } };
							}
							if (sql.includes("UPDATE studio_broadcasts") && sql.includes("SET state = 'connecting'")) {
								broadcast!.state = "connecting";
								broadcast!.cloudflare_live_input_id = values[0];
								broadcast!.realtimekit_recording_id = values[1];
								broadcast!.hls_playback_url = values[2];
								broadcast!.llhls_playback_url = values[3];
								broadcast!.dash_playback_url = values[4];
							} else if (sql.includes("UPDATE studio_broadcasts") && sql.includes("SET state = 'live'")) {
								broadcast!.state = "live";
								broadcast!.started_at = values[0];
							} else if (sql.includes("UPDATE studio_broadcasts") && sql.includes("SET state = 'ended'")) {
								broadcast!.state = "ended";
							}
							return { meta: { changes: 1 } };
						},
						async first() {
							if (sql.includes("FROM studio_broadcasts")) return broadcast;
							return null;
						},
						async all() {
							return { results: [] };
						},
					};
				},
			};
		},
	} as unknown as D1Database;
	return { db, getBroadcast: () => broadcast };
}

beforeEach(() => {
	studioMocks.getStudioSession.mockResolvedValue(session);
	studioMocks.userCanManageStudioSession.mockResolvedValue(true);
});

afterEach(() => {
	vi.restoreAllMocks();
	vi.unstubAllGlobals();
});

describe("Cloud broadcast orchestrator", () => {
	it("starts a cloud RTMPS + RealtimeKit broadcast, transitions to live, and stops cleanly", async () => {
		const store = createBroadcastDb();
		let streamState = "disconnected";
		const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
			const url = String(input);
			if (url.endsWith("/stream/live_inputs") && init?.method === "POST") {
				const body = JSON.parse(String(init.body));
				expect(body.preferLowLatency).toBe(true);
				return Response.json({
					success: true,
					result: {
						uid: "live-input-1",
						rtmps: { url: "rtmps://live.cloudflare.com:443/live/", streamKey: "rtmps-key" },
						playback: {
							hls: "https://customer-demo.cloudflarestream.com/live-input-1/manifest/video.m3u8",
							dash: "https://customer-demo.cloudflarestream.com/live-input-1/manifest/video.mpd",
						},
					},
				});
			}
			if (url.includes("/realtime/kit/app-1/recordings") && init?.method === "POST") {
				const body = JSON.parse(String(init.body));
				expect(body.url).toMatch(/^https:\/\/rawkode\.studio\/studio\/session-1\/program\//);
				expect(body.rtmp_out_config.rtmp_url).toBe("rtmps://live.cloudflare.com:443/live/rtmps-key");
				return Response.json({ success: true, data: { id: "rec-1", status: "INVOKED" } });
			}
			if (url.includes("/stream/live_inputs/live-input-1/outputs")) {
				return Response.json({ success: true, result: [] });
			}
			if (url.includes("/stream/live_inputs/live-input-1")) {
				return Response.json({
					success: true,
					result: { uid: "live-input-1", status: { current: { state: streamState } } },
				});
			}
			if (url.includes("/realtime/kit/app-1/recordings/rec-1") && init?.method === "GET") {
				return Response.json({ success: true, data: { id: "rec-1", status: "RECORDING" } });
			}
			if (url.includes("/realtime/kit/app-1/recordings/rec-1") && init?.method === "PUT") {
				return Response.json({ success: true, data: { id: "rec-1", status: "STOPPING" } });
			}
			throw new Error(`Unexpected fetch: ${init?.method ?? "GET"} ${url}`);
		});
		vi.stubGlobal("fetch", fetchMock);

		const env = {
			CLOUDFLARE_ACCOUNT_ID: "acct-1",
			CLOUDFLARE_STREAM_API_TOKEN: "stream-token",
			REALTIMEKIT_API_TOKEN: "rtk-token",
			REALTIMEKIT_APP_ID: "app-1",
			STUDIO_DB: store.db,
			STUDIO_SECRETS_ENCRYPTION_KEY: "test-encryption-key-material",
		} as StudioEnv;

		const started = await startCloudBroadcast(env, user, {
			origin: "https://rawkode.studio",
			sessionId: "session-1",
		});
		expect(started.state).toBe("connecting");
		expect(started.llhlsPlaybackUrl).toContain("protocol=llhls");

		streamState = "connected";
		const live = await getCloudBroadcastStatus(env, user, "session-1");
		expect(live.state).toBe("live");

		const stopped = await stopCloudBroadcast(env, user, "session-1");
		expect(stopped.state).toBe("ended");
	});
});
