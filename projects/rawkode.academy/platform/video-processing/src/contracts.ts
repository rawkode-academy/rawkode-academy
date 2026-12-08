// What a processing job is and what it may touch. Plain TypeScript: the Worker,
// the container and the tests all import it, so nothing here needs workerd.

export const CONTENT_BUCKET = "rawkode-academy-content";

/** The virtual host the container reaches the content bucket through. See gateway.ts. */
export const GATEWAY_HOST = "content.r2";

export type SourceFormat = "mkv" | "mp4" | "webm";

/** The Studio recording a transcode belongs to. Written into the canonical transcode status so ingest can attribute the output. */
export interface StudioIdentity {
	studioSessionId: string;
	recordingId: string;
	sourceBucket: string;
	sourceEtag: string;
}

/** Extract the audio track of a video as MP3. */
export interface Mp3Request {
	kind: "mp3";
	/** Idempotency key: the same id is the same job, however many times it is sent. */
	jobId: string;
	videoId: string;
	/** Defaults to videos/<id>/<id>.mkv, then videos/<id>/original.mkv. */
	sourceKey?: string;
	/** Defaults to videos/<id>/<id>.mp3. */
	outputKey?: string;
}

/** Transcode a recording into the HLS ladder, original.mkv and original.mp3 under outputPrefix. */
export interface TranscodeRequest {
	kind: "transcode";
	jobId: string;
	videoId: string;
	/** Defaults to videos/<id>/original.mkv. */
	sourceKey?: string;
	sourceFormat?: SourceFormat;
	/** Defaults to videos/<id>/. */
	outputPrefix?: string;
	studio?: StudioIdentity;
}

export type ProcessingRequest = Mp3Request | TranscodeRequest;
export type JobKind = ProcessingRequest["kind"];

export interface Mp3Spec {
	kind: "mp3";
	jobId: string;
	videoId: string;
	sourceKey: string;
	outputKey: string;
}

export interface TranscodeSpec {
	kind: "transcode";
	jobId: string;
	videoId: string;
	sourceKey: string;
	sourceFormat: SourceFormat;
	outputPrefix: string;
	studio?: StudioIdentity;
}

/** A request with every default filled in; what the container is given. */
export type JobSpec = Mp3Spec | TranscodeSpec;

/** What a job's container may read and write, which is all the gateway lets it reach. */
export interface Permissions {
	read: string[];
	/** Exact keys it may write. */
	writeKeys: string[];
	/** Prefixes (ending in "/") it may write under. */
	writePrefixes: string[];
}

const SEGMENT = /^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$/;
const JOB_ID = /^[A-Za-z0-9][A-Za-z0-9._:-]{0,199}$/;

export const isSafeKey = (key: unknown): key is string =>
	typeof key === "string" && key.length > 0 && key.length <= 512 && key.split("/").every((part) => SEGMENT.test(part) && part !== "." && part !== "..");

const isSafePrefix = (prefix: unknown): prefix is string => typeof prefix === "string" && prefix.endsWith("/") && isSafeKey(prefix.slice(0, -1));

const text = (value: unknown, name: string): string => {
	if (typeof value !== "string" || !SEGMENT.test(value)) throw new Error(`${name} must be a simple identifier`);
	return value;
};

const formatOf = (value: unknown): SourceFormat => {
	if (value === undefined) return "mkv";
	if (value === "mkv" || value === "mp4" || value === "webm") return value;
	throw new Error("sourceFormat must be mkv, mp4 or webm");
};

/** Checks an untrusted request (a queue message or an RPC argument) and returns it typed, or throws what is wrong. */
export const parseRequest = (input: unknown): ProcessingRequest => {
	if (!input || typeof input !== "object") throw new Error("a processing request is an object");
	const body = input as Record<string, unknown>;
	if (typeof body.jobId !== "string" || !JOB_ID.test(body.jobId)) throw new Error("jobId must be 1-200 letters, digits or . _ : -");
	const common = { jobId: body.jobId, videoId: text(body.videoId, "videoId") };
	if (body.sourceKey !== undefined && !isSafeKey(body.sourceKey)) throw new Error("sourceKey is not a safe object key");
	if (body.kind === "mp3") {
		if (body.outputKey !== undefined && !isSafeKey(body.outputKey)) throw new Error("outputKey is not a safe object key");
		return { kind: "mp3", ...common, ...(body.sourceKey ? { sourceKey: body.sourceKey as string } : {}), ...(body.outputKey ? { outputKey: body.outputKey as string } : {}) };
	}
	if (body.kind === "transcode") {
		if (body.outputPrefix !== undefined && !isSafePrefix(body.outputPrefix)) throw new Error("outputPrefix must be a safe key prefix ending in /");
		let studio: StudioIdentity | undefined;
		if (body.studio !== undefined) {
			const s = body.studio as Record<string, unknown> | null;
			if (!s || typeof s !== "object") throw new Error("studio must be an object");
			if (typeof s.sourceBucket !== "string" || typeof s.sourceEtag !== "string") throw new Error("studio needs sourceBucket and sourceEtag");
			studio = { studioSessionId: text(s.studioSessionId, "studio.studioSessionId"), recordingId: text(s.recordingId, "studio.recordingId"), sourceBucket: s.sourceBucket, sourceEtag: s.sourceEtag };
		}
		return {
			kind: "transcode",
			...common,
			...(body.sourceKey ? { sourceKey: body.sourceKey as string } : {}),
			...(body.sourceFormat !== undefined ? { sourceFormat: formatOf(body.sourceFormat) } : {}),
			...(body.outputPrefix ? { outputPrefix: body.outputPrefix as string } : {}),
			...(studio ? { studio } : {}),
		};
	}
	throw new Error("kind must be mp3 or transcode");
};

/** Fills a transcode request's defaults. The source must exist; `exists` says whether a key does (R2 head in the Worker, a stub in tests). */
export const resolveSpec = async (request: ProcessingRequest, exists: (key: string) => Promise<boolean>): Promise<JobSpec> => {
	if (request.kind === "mp3") {
		const sourceKey = request.sourceKey ?? ((await exists(`videos/${request.videoId}/${request.videoId}.mkv`)) ? `videos/${request.videoId}/${request.videoId}.mkv` : `videos/${request.videoId}/original.mkv`);
		return { kind: "mp3", jobId: request.jobId, videoId: request.videoId, sourceKey, outputKey: request.outputKey ?? `videos/${request.videoId}/${request.videoId}.mp3` };
	}
	const outputPrefix = request.outputPrefix ?? `videos/${request.videoId}/`;
	return {
		kind: "transcode",
		jobId: request.jobId,
		videoId: request.videoId,
		sourceKey: request.sourceKey ?? `${outputPrefix}original.mkv`,
		sourceFormat: request.sourceFormat ?? "mkv",
		outputPrefix,
		...(request.studio ? { studio: request.studio } : {}),
	};
};

export const permissionsFor = (spec: JobSpec): Permissions =>
	spec.kind === "mp3" ? { read: [spec.sourceKey], writeKeys: [spec.outputKey], writePrefixes: [] } : { read: [spec.sourceKey], writeKeys: [], writePrefixes: [spec.outputPrefix] };

export const canRead = (permissions: Permissions, key: string): boolean => isSafeKey(key) && (permissions.read.includes(key) || canWrite(permissions, key));

export const canWrite = (permissions: Permissions, key: string): boolean =>
	isSafeKey(key) && (permissions.writeKeys.includes(key) || permissions.writePrefixes.some((prefix) => key.startsWith(prefix) && key.length > prefix.length));

// The canonical transcode status document. Studio recording ingest reads it to
// decide whether an output belongs to the recording it is looking at, so its
// fields are a contract with platform/studio-recording-ingest.

export type TranscodeStatusName = "queued" | "running" | "complete" | "failed";

export interface TranscodeStatusDocument {
	status: TranscodeStatusName;
	videoId: string;
	studioSessionId: string | null;
	recordingId: string | null;
	sourceBucket: string;
	sourceKey: string;
	sourceEtag: string | null;
	sourceFormat: SourceFormat;
	outputPrefix: string;
	startedAt?: string;
	completedAt?: string;
	failedAt?: string;
	error?: string;
}

export const transcodeStatusKey = (outputPrefix: string): string => `${outputPrefix}transcode-status.json`;

export const buildTranscodeStatus = (spec: TranscodeSpec, status: TranscodeStatusName, at: Date, error?: string): TranscodeStatusDocument => {
	const iso = at.toISOString();
	return {
		status,
		videoId: spec.videoId,
		studioSessionId: spec.studio?.studioSessionId ?? null,
		recordingId: spec.studio?.recordingId ?? null,
		sourceBucket: spec.studio?.sourceBucket ?? CONTENT_BUCKET,
		sourceKey: spec.sourceKey,
		sourceEtag: spec.studio?.sourceEtag ?? null,
		sourceFormat: spec.sourceFormat,
		outputPrefix: spec.outputPrefix,
		...(status === "complete" ? { completedAt: iso } : status === "failed" ? { failedAt: iso, error: error ?? "unknown error" } : { startedAt: iso }),
	};
};
