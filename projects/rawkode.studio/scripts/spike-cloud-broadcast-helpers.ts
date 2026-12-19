export interface SpikeLiveInputConfig {
	enabled: true;
	meta: {
		name: string;
		studioPurpose: "broadcast-spike";
	};
	preferLowLatency: true;
	recording: {
		mode: "off";
	};
}

export interface SpikeRecordingPayload {
	audio_config: {
		channel: "stereo";
		codec: "AAC";
		export_file: false;
	};
	meeting_id: string;
	realtimekit_bucket_config: {
		enabled: false;
	};
	rtmp_out_config: {
		rtmp_url: string;
	};
	url: string;
	video_config: {
		codec: "H264";
		export_file: false;
		height: 1080;
		width: 1920;
	};
}

export function buildSpikeLiveInputBody(): SpikeLiveInputConfig {
	return {
		enabled: true,
		preferLowLatency: true,
		recording: { mode: "off" },
		meta: {
			name: "studio-spike",
			studioPurpose: "broadcast-spike",
		},
	};
}

export function combineRtmpsTarget(serverUrl: string, streamKey: string): string {
	const base = serverUrl.trim();
	const key = streamKey.trim();
	if (!base || !key) {
		throw new Error("RTMPS server URL and stream key are required.");
	}
	return base.endsWith("/") ? `${base}${key}` : `${base}/${key}`;
}

export function buildSpikeRecordingPayload(input: {
	meetingId: string;
	programUrl: string;
	rtmpsServerUrl: string;
	rtmpsStreamKey: string;
}): SpikeRecordingPayload {
	const url = new URL(input.programUrl);
	if (url.protocol !== "https:" && url.protocol !== "http:") {
		throw new Error("SPIKE_PROGRAM_URL must use http or https.");
	}
	return {
		meeting_id: input.meetingId,
		url: url.toString(),
		rtmp_out_config: {
			rtmp_url: combineRtmpsTarget(input.rtmpsServerUrl, input.rtmpsStreamKey),
		},
		video_config: {
			codec: "H264",
			width: 1920,
			height: 1080,
			export_file: false,
		},
		audio_config: {
			codec: "AAC",
			channel: "stereo",
			export_file: false,
		},
		realtimekit_bucket_config: {
			enabled: false,
		},
	};
}

export function summarizeLiveInputStatus(liveInput: unknown): {
	errors: string[];
	ingestProtocol: string | null;
	llhlsIncompatible: boolean;
	state: string | null;
} {
	if (!liveInput || typeof liveInput !== "object") {
		return { errors: [], ingestProtocol: null, llhlsIncompatible: false, state: null };
	}
	const record = liveInput as Record<string, unknown>;
	const status = record.status;
	let state: string | null = null;
	let ingestProtocol: string | null = null;
	if (typeof status === "string") {
		state = status;
	} else if (status && typeof status === "object") {
		const current = (status as { current?: Record<string, unknown> | null }).current;
		if (current && typeof current === "object") {
			state = typeof current.state === "string" ? current.state : null;
			ingestProtocol = typeof current.ingestProtocol === "string" ? current.ingestProtocol : null;
		}
	}
	const serialized = JSON.stringify(status ?? "");
	const llhlsIncompatible = serialized.includes("ERR_LIVE_INPUT_LLHLS_INCOMPATIBLE");
	const errors: string[] = [];
	if (llhlsIncompatible) {
		errors.push("ERR_LIVE_INPUT_LLHLS_INCOMPATIBLE");
	}
	return { errors, ingestProtocol, llhlsIncompatible, state };
}
