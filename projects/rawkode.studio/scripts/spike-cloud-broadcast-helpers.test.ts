import { describe, expect, it } from "vitest";
import {
	buildSpikeLiveInputBody,
	buildSpikeRecordingPayload,
	combineRtmpsTarget,
	summarizeLiveInputStatus,
} from "./spike-cloud-broadcast-helpers";

describe("spike-cloud-broadcast helpers", () => {
	it("builds an LL-HLS live input request body", () => {
		expect(buildSpikeLiveInputBody()).toEqual({
			enabled: true,
			preferLowLatency: true,
			recording: { mode: "off" },
			meta: { name: "studio-spike", studioPurpose: "broadcast-spike" },
		});
	});

	it("combines RTMPS URL and stream key cleanly", () => {
		expect(combineRtmpsTarget("rtmps://live.cloudflare.com:443/live/", "abc")).toBe(
			"rtmps://live.cloudflare.com:443/live/abc",
		);
		expect(combineRtmpsTarget("rtmps://live.cloudflare.com:443/live", "abc")).toBe(
			"rtmps://live.cloudflare.com:443/live/abc",
		);
	});

	it("builds a 1080p H264/AAC RealtimeKit recording payload", () => {
		const payload = buildSpikeRecordingPayload({
			meetingId: "mtg-1",
			programUrl: "https://rawkode.studio/studio/s1/program/tok",
			rtmpsServerUrl: "rtmps://live.cloudflare.com:443/live/",
			rtmpsStreamKey: "secret-key",
		});
		expect(payload.meeting_id).toBe("mtg-1");
		expect(payload.rtmp_out_config.rtmp_url).toBe("rtmps://live.cloudflare.com:443/live/secret-key");
		expect(payload.video_config).toMatchObject({ codec: "H264", width: 1920, height: 1080, export_file: false });
		expect(payload.audio_config).toMatchObject({ codec: "AAC", channel: "stereo", export_file: false });
		expect(payload.realtimekit_bucket_config.enabled).toBe(false);
	});

	it("detects connected state and LL-HLS incompatibility warnings", () => {
		expect(summarizeLiveInputStatus({
			status: { current: { state: "connected", ingestProtocol: "rtmp" } },
		})).toEqual({
			errors: [],
			ingestProtocol: "rtmp",
			llhlsIncompatible: false,
			state: "connected",
		});
		expect(summarizeLiveInputStatus({
			status: { current: { state: "connected" }, history: ["ERR_LIVE_INPUT_LLHLS_INCOMPATIBLE"] },
		})).toMatchObject({
			llhlsIncompatible: true,
			errors: ["ERR_LIVE_INPUT_LLHLS_INCOMPATIBLE"],
		});
	});
});
