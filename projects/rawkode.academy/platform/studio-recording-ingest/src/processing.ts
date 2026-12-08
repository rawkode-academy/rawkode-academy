import type { StudioRecordingReadyMarker } from "./contracts.js";

// Hands a ready recording to platform/video-processing, which transcodes it in a
// Cloudflare Container. Studio recording ingest decides *whether* a recording
// may become a VOD (claims, source checks); video-processing does the work.

/** The part of video-processing's RPC surface ingest uses (platform/video-processing/src/worker.ts). */
export interface VideoProcessingService {
	start(request: TranscodeRequest): Promise<{ jobId: string; status: string }>;
}

export interface TranscodeRequest {
	kind: "transcode";
	jobId: string;
	videoId: string;
	sourceKey: string;
	sourceFormat: StudioRecordingReadyMarker["sourceFormat"];
	outputPrefix: string;
	studio: {
		studioSessionId: string;
		recordingId: string;
		sourceBucket: string;
		sourceEtag: string;
	};
}

function bytesToHex(bytes: Uint8Array): string {
	return [...bytes].map((byte) => byte.toString(16).padStart(2, "0")).join("");
}

/**
 * A token derived from the complete immutable recording identity. It is the
 * job's id in video-processing, which returns the job already running for an id
 * instead of starting another, so asking twice (a redelivery, a lost response)
 * can never run a recording twice.
 */
export async function createStudioDispatchToken(
	marker: StudioRecordingReadyMarker,
): Promise<string> {
	const identity = JSON.stringify([
		marker.videoId,
		marker.studioSessionId,
		marker.recordingId,
		marker.sourceBucket,
		marker.sourceKey,
		marker.sourceEtag,
		marker.sourceFormat,
		marker.outputPrefix,
	]);
	const digest = await crypto.subtle.digest(
		"SHA-256",
		new TextEncoder().encode(identity),
	);
	return `studio-${bytesToHex(new Uint8Array(digest))}`;
}

/** Starts (or finds) the transcode job for a recording and returns its job id. */
export async function startTranscodingJob(
	service: VideoProcessingService,
	marker: StudioRecordingReadyMarker,
	dispatchToken: string,
): Promise<string> {
	const job = await service.start({
		kind: "transcode",
		jobId: dispatchToken,
		videoId: marker.videoId,
		sourceKey: marker.sourceKey,
		sourceFormat: marker.sourceFormat,
		outputPrefix: marker.outputPrefix,
		studio: {
			studioSessionId: marker.studioSessionId,
			recordingId: marker.recordingId,
			sourceBucket: marker.sourceBucket,
			sourceEtag: marker.sourceEtag,
		},
	});
	if (!job.jobId) {
		throw new Error("video-processing returned no job id");
	}
	return job.jobId;
}
