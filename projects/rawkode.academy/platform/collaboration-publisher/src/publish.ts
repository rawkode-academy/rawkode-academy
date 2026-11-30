import {
	assertReadyMarkerPathContract,
	createCanonicalStreamKey,
	createReadyMarkerKey,
	createTranscodeStatusKey,
	normalizeEtag,
	type StudioRecordingReadyMarker,
} from "../../studio-recording-ingest/src/contracts.js";

// Publishing an approved cut, once: copy it out of the private drafts bucket,
// hand it to studio-recording-ingest for HLS (one recording per video id, for
// good), upload it to YouTube as Unlisted through youtube-sync, then mark the
// review published and tell David. Every step is idempotent, so a retried step
// or a retried publication resumes where it stopped.

/** The ingest's studio session for every collaboration review. */
export const STUDIO_SESSION = "collaboration-reviews";
const MAX_QUOTA_WAITS = 8;
const HLS_POLL = "2 minutes";
const HLS_POLL_MINUTES = 2;

export interface StoredObject {
	size: number;
	etag: string;
}
export interface Bucket {
	head(key: string): Promise<StoredObject | null>;
	get(key: string): Promise<(StoredObject & { body: ReadableStream; text(): Promise<string> }) | null>;
	put(key: string, value: ReadableStream | string, options?: { httpMetadata?: { contentType?: string }; customMetadata?: Record<string, string> }): Promise<StoredObject | null>;
}

export type UploadResult =
	| { status: "uploaded"; youtubeId: string; playlistItemId: string | null; warning?: string }
	| { status: "deferred"; retryAt: string; reason: string }
	| { status: "failed"; code: string; message: string };

export interface PublishEnv {
	DB: D1Database;
	DRAFTS: Bucket;
	CONTENT: Bucket;
	YOUTUBE: { upload(input: unknown): Promise<UploadResult> };
	EMAIL?: { sendServiceEmail(options: unknown): Promise<{ success: boolean; error?: string }> };
	CONTENT_BUCKET: string;
	CONTENT_ORIGIN: string;
	PORTAL_ORIGIN: string;
	NOTIFY_EMAIL: string;
	HLS_WAIT_HOURS: string;
}

export interface StepConfig {
	retries?: { limit: number; delay: string | number; backoff?: "constant" | "linear" | "exponential" };
	timeout?: string | number;
}
/** The parts of a Workflow step used here. */
export interface Step {
	do<T>(name: string, config: StepConfig, run: () => Promise<T>): Promise<T>;
	sleep(name: string, duration: string): Promise<void>;
	sleepUntil(name: string, at: Date): Promise<void>;
}

export interface PublishDeps {
	/** An error the workflow must not retry. */
	fail(message: string): Error;
	/** A stream R2 can store: one whose length is known. */
	fixedLength(body: ReadableStream, size: number): ReadableStream;
}

export interface Params {
	reviewId: string;
	attempt: number;
}

export interface Plan {
	reviewId: string;
	attempt: number;
	videoId: string;
	version: number;
	reviewTitle: string;
	storageKey: string;
	sizeBytes: number | null;
	youtubeTitle: string;
	youtubeDescription: string;
	playlistId: string | null;
	recordingId: string;
	sourceKey: string;
}

export interface Source {
	sourceKey: string;
	etag: string;
	size: number;
}

// Academy video ids are cuid2: a letter, then lowercase letters and digits.
export const isCuid2 = (id: string) => /^[a-z][a-z0-9]{23,31}$/.test(id);

// What every Academy video has in videos/<id>/ once it is encoded: the remuxed
// original, its audio and the HLS playlist, as the importer and the transcoding
// job leave it. A cut isn't published until all three are there.
export const ENCODED_FILES = ["original.mkv", "original.mp3", "stream.m3u8"] as const;

const RETRY: StepConfig = { retries: { limit: 5, delay: "30 seconds", backoff: "exponential" }, timeout: "5 minutes" };
const COPY: StepConfig = { retries: { limit: 5, delay: "1 minute", backoff: "exponential" }, timeout: "30 minutes" };
const UPLOAD: StepConfig = { retries: { limit: 6, delay: "2 minutes", backoff: "exponential" }, timeout: "45 minutes" };
const NOTIFY: StepConfig = { retries: { limit: 3, delay: "1 minute", backoff: "exponential" }, timeout: "1 minute" };

const seconds = () => Math.floor(Date.now() / 1000);
export const youtubeRequestId = (plan: Pick<Plan, "reviewId" | "version">) => `review-${plan.reviewId}-v${plan.version}`;
export const streamUrl = (env: Pick<PublishEnv, "CONTENT_ORIGIN">, videoId: string) => `${env.CONTENT_ORIGIN}/${createCanonicalStreamKey(`videos/${videoId}/`)}`;

const setPublication = (env: Pick<PublishEnv, "DB">, plan: Pick<Plan, "reviewId" | "attempt">, fields: Record<string, string | number | null>) => {
	const names = Object.keys(fields);
	return env.DB.prepare(
		`UPDATE review_publications SET ${names.map((name, i) => `${name} = ?${i + 4}`).join(", ")}, updated_at = ?3 WHERE review_id = ?1 AND attempt = ?2 AND status = 'running'`,
	)
		.bind(plan.reviewId, plan.attempt, seconds(), ...names.map((name) => fields[name]))
		.run();
};

interface PlanRow {
	status: string;
	attempt: number;
	version: number;
	recording_id: string | null;
	video_id: string;
	title: string;
	state: string;
	approved_version: number | null;
	youtube_title: string | null;
	youtube_description: string | null;
	youtube_playlist_id: string | null;
	storage_key: string | null;
	size_bytes: number | null;
	sides: number;
}

/** The approved cut to publish, checked again against the database: never publish a cut both sides didn't approve. */
export async function loadPlan(env: Pick<PublishEnv, "DB">, params: Params, deps: Pick<PublishDeps, "fail">): Promise<Plan> {
	const read = () =>
		env.DB.prepare(
			`SELECT p.status, p.attempt, p.version, p.recording_id, r.video_id, r.title, r.state, r.approved_version,
			        r.youtube_title, r.youtube_description, r.youtube_playlist_id, v.storage_key, v.size_bytes,
			        (SELECT COUNT(DISTINCT a.side) FROM review_approvals a WHERE a.review_id = p.review_id AND a.version = p.version) AS sides
			 FROM review_publications p
			 JOIN reviews r ON r.id = p.review_id
			 LEFT JOIN review_versions v ON v.review_id = p.review_id AND v.version = p.version
			 WHERE p.review_id = ?1`,
		)
			.bind(params.reviewId)
			.first<PlanRow>();
	const row = await read();
	if (!row) throw deps.fail(`No publication is queued for review ${params.reviewId}`);
	if (row.status !== "running" || row.attempt !== params.attempt) throw deps.fail(`Attempt ${params.attempt} of ${params.reviewId} was superseded`);
	if (row.state !== "approved" || row.approved_version !== row.version || row.sides !== 2) {
		throw deps.fail(`Cut ${row.version} of ${params.reviewId} isn't approved by both sides`);
	}
	const storageKey = row.storage_key;
	const youtubeTitle = row.youtube_title;
	if (!storageKey) throw deps.fail(`Cut ${row.version} of ${params.reviewId} isn't in the drafts bucket`);
	if (!youtubeTitle) throw deps.fail(`Review ${params.reviewId} has no YouTube title`);
	if (!isCuid2(row.video_id)) throw deps.fail(`${row.video_id} isn't an Academy video id (cuid2); videos/<id>/ is only for those`);
	// One recording per review and cut, so a retry hands the ingest the same recording.
	const recordingId = `${params.reviewId}-v${row.version}`;
	return {
		reviewId: params.reviewId,
		attempt: params.attempt,
		videoId: row.video_id,
		version: row.version,
		reviewTitle: row.title,
		storageKey,
		sizeBytes: row.size_bytes,
		youtubeTitle,
		youtubeDescription: row.youtube_description ?? "",
		playlistId: row.youtube_playlist_id,
		recordingId,
		sourceKey: `studio/recordings/${STUDIO_SESSION}/${recordingId}/source.mp4`,
	};
}

/** Copies the approved cut to the ingest path in the content bucket, once. */
export async function copySource(env: Pick<PublishEnv, "DB" | "DRAFTS" | "CONTENT">, plan: Plan, deps: PublishDeps): Promise<Source> {
	const copied = await env.CONTENT.head(plan.sourceKey);
	if (copied) {
		if (plan.sizeBytes !== null && copied.size !== plan.sizeBytes) throw deps.fail(`${plan.sourceKey} isn't the approved cut (${copied.size} bytes)`);
		await setPublication(env, plan, { source_key: plan.sourceKey, source_etag: normalizeEtag(copied.etag) });
		return { sourceKey: plan.sourceKey, etag: normalizeEtag(copied.etag), size: copied.size };
	}
	await setPublication(env, plan, { hls_status: "copying" });
	const draft = await env.DRAFTS.get(plan.storageKey);
	if (!draft) throw deps.fail(`The approved cut is gone from the drafts bucket (${plan.storageKey})`);
	if (plan.sizeBytes !== null && draft.size !== plan.sizeBytes) {
		await draft.body.cancel();
		throw deps.fail(`${plan.storageKey} changed after it was delivered (${draft.size} bytes, not ${plan.sizeBytes})`);
	}
	const put = await env.CONTENT.put(plan.sourceKey, deps.fixedLength(draft.body, draft.size), {
		httpMetadata: { contentType: "video/mp4" },
		customMetadata: { reviewId: plan.reviewId, version: String(plan.version) },
	});
	if (!put) throw new Error(`Copying to ${plan.sourceKey} failed`);
	const etag = normalizeEtag(put.etag);
	await setPublication(env, plan, { source_key: plan.sourceKey, source_etag: etag });
	return { sourceKey: plan.sourceKey, etag, size: put.size };
}

const readStatus = async (env: Pick<PublishEnv, "CONTENT">, videoId: string) => {
	const object = await env.CONTENT.get(createTranscodeStatusKey(`videos/${videoId}/`));
	if (!object) return null;
	try {
		const value = JSON.parse(await object.text()) as Record<string, unknown>;
		return { status: String(value.status ?? ""), recordingId: String(value.recordingId ?? ""), error: typeof value.error === "string" ? value.error : null };
	} catch {
		return { status: "unreadable", recordingId: "", error: null };
	}
};

export const readyMarker = (env: Pick<PublishEnv, "CONTENT_BUCKET">, plan: Plan, source: Source): StudioRecordingReadyMarker => ({
	contractVersion: 1,
	videoId: plan.videoId,
	studioSessionId: STUDIO_SESSION,
	recordingId: plan.recordingId,
	sourceBucket: env.CONTENT_BUCKET,
	sourceKey: source.sourceKey,
	sourceEtag: source.etag,
	sourceFormat: "mp4",
	outputPrefix: `videos/${plan.videoId}/`,
});

/**
 * Writes ready.json, which studio-recording-ingest picks up to encode HLS into
 * videos/<videoId>/. A video id is encoded once: a prefix that already belongs
 * to another recording is an error, never a re-encode.
 */
export async function handToIngest(env: Pick<PublishEnv, "DB" | "CONTENT" | "CONTENT_BUCKET">, plan: Plan, source: Source, deps: Pick<PublishDeps, "fail">) {
	const marker = readyMarker(env, plan, source);
	const key = createReadyMarkerKey(marker);
	try {
		assertReadyMarkerPathContract(marker, key);
	} catch (error) {
		throw deps.fail(`The ready marker breaks the ingest contract: ${error instanceof Error ? error.message : error}`);
	}
	const status = await readStatus(env, plan.videoId);
	if (status && status.recordingId !== plan.recordingId) {
		throw deps.fail(`videos/${plan.videoId}/ already has a recording (${status.recordingId || "unattributed"}); a video id is encoded once`);
	}
	if (!status && (await env.CONTENT.head(createCanonicalStreamKey(marker.outputPrefix)))) {
		throw deps.fail(`videos/${plan.videoId}/ already has a stream; a video id is encoded once`);
	}
	if (!(await env.CONTENT.head(key))) {
		await env.CONTENT.put(key, JSON.stringify(marker, null, 2), { httpMetadata: { contentType: "application/json" } });
	}
	await setPublication(env, plan, { hls_status: status?.status === "running" ? "running" : "queued", recording_id: plan.recordingId });
}

/** Where the encode is, from the ingest's transcode-status.json. */
export async function checkHls(env: Pick<PublishEnv, "DB" | "CONTENT" | "CONTENT_ORIGIN">, plan: Plan): Promise<{ state: "waiting" | "running" | "complete" | "failed"; detail: string | null }> {
	const status = await readStatus(env, plan.videoId);
	let result: { state: "waiting" | "running" | "complete" | "failed"; detail: string | null };
	if (!status) result = { state: "waiting", detail: null };
	else if (status.recordingId !== plan.recordingId) result = { state: "failed", detail: `videos/${plan.videoId}/ belongs to recording ${status.recordingId}` };
	else if (status.status === "complete") {
		const missing = [];
		for (const file of ENCODED_FILES) if (!(await env.CONTENT.head(`videos/${plan.videoId}/${file}`))) missing.push(file);
		result = missing.length ? { state: "failed", detail: `the encode reported complete but videos/${plan.videoId}/ has no ${missing.join(", ")}` } : { state: "complete", detail: null };
	}
	else if (status.status === "failed") result = { state: "failed", detail: status.error ?? "the encode failed" };
	else result = { state: status.status === "running" ? "running" : "waiting", detail: null };
	const hls = result.state === "waiting" ? "queued" : result.state;
	await setPublication(env, plan, result.state === "complete" ? { hls_status: hls, stream_url: streamUrl(env, plan.videoId) } : { hls_status: hls });
	return result;
}

/** Asks youtube-sync, the only YouTube writer, to upload the copy as Unlisted. */
export async function uploadToYouTube(env: Pick<PublishEnv, "DB" | "YOUTUBE">, plan: Plan, source: Source): Promise<UploadResult> {
	await setPublication(env, plan, { youtube_status: "uploading" });
	const result = await env.YOUTUBE.upload({
		requestId: youtubeRequestId(plan),
		videoId: plan.videoId,
		sourceKey: source.sourceKey,
		sizeBytes: source.size,
		title: plan.youtubeTitle,
		description: plan.youtubeDescription,
		privacy: "unlisted",
		playlistId: plan.playlistId,
	});
	if (result.status === "uploaded") {
		await setPublication(env, plan, { youtube_status: "uploaded", youtube_id: result.youtubeId, ...(result.warning ? { error: `Warning: ${result.warning}` } : {}) });
	} else {
		await setPublication(env, plan, { youtube_status: result.status === "deferred" ? "waiting" : "failed" });
	}
	return result;
}

export async function markPublished(env: Pick<PublishEnv, "DB">, plan: Plan) {
	const now = seconds();
	await env.DB.batch([
		env.DB.prepare(
			"UPDATE review_publications SET status = 'published', published_at = ?3, updated_at = ?3 WHERE review_id = ?1 AND attempt = ?2 AND status = 'running'",
		).bind(plan.reviewId, plan.attempt, now),
		env.DB.prepare("UPDATE reviews SET state = 'published' WHERE id = ?1 AND state = 'approved' AND approved_version = ?2").bind(plan.reviewId, plan.version),
	]);
	return env.DB.prepare("SELECT youtube_id, stream_url, error FROM review_publications WHERE review_id = ?1").bind(plan.reviewId).first<{ youtube_id: string | null; stream_url: string | null; error: string | null }>();
}

/** Records a failure for staff to see and retry. A superseded attempt changes nothing. */
export async function markFailed(env: Pick<PublishEnv, "DB">, params: Params, message: string) {
	const result = await env.DB.prepare(
		"UPDATE review_publications SET status = 'failed', error = ?3, updated_at = ?4 WHERE review_id = ?1 AND attempt = ?2 AND status = 'running'",
	)
		.bind(params.reviewId, params.attempt, message.slice(0, 2000), seconds())
		.run();
	return result.meta.changes > 0;
}

/** Tells David, and only David. Best effort: the review page shows the state either way. */
export async function notify(env: Pick<PublishEnv, "EMAIL" | "NOTIFY_EMAIL">, subject: string, lines: string[]) {
	if (!env.EMAIL || !env.NOTIFY_EMAIL) return { sent: false };
	const text = lines.join("\n");
	const html = lines.map((line) => `<p>${line.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;")}</p>`).join("");
	const result = await env.EMAIL.sendServiceEmail({ recipient: { email: env.NOTIFY_EMAIL, name: "David" }, content: { subject, textBody: text, htmlBody: html } });
	if (!result.success) console.error(JSON.stringify({ operation: "notify", error: result.error ?? "unknown" }));
	return { sent: result.success };
}

export async function publish(env: PublishEnv, step: Step, deps: PublishDeps, params: Params) {
	const reviewUrl = `${env.PORTAL_ORIGIN}/reviews/${params.reviewId}`;
	try {
		const plan = await step.do("load the approved cut", RETRY, () => loadPlan(env, params, deps));
		const source = await step.do("copy the approved cut out of drafts", COPY, () => copySource(env, plan, deps));
		await step.do("hand it to the HLS ingest", RETRY, () => handToIngest(env, plan, source, deps));

		// The encode runs while YouTube uploads.
		for (let wait = 1; ; wait++) {
			const result = await step.do(`upload to YouTube (${wait})`, UPLOAD, () => uploadToYouTube(env, plan, source));
			if (result.status === "uploaded") break;
			if (result.status === "failed") throw deps.fail(`YouTube refused the upload: ${result.message}`);
			if (wait >= MAX_QUOTA_WAITS) throw deps.fail(`YouTube's quota was still used up after ${MAX_QUOTA_WAITS} resets`);
			await step.sleepUntil(`wait for YouTube's quota (${wait})`, new Date(result.retryAt));
		}

		const checks = Math.max(1, Math.ceil(((Number(env.HLS_WAIT_HOURS) || 6) * 60) / HLS_POLL_MINUTES));
		for (let check = 1; ; check++) {
			const hls = await step.do(`check the HLS encode (${check})`, RETRY, () => checkHls(env, plan));
			if (hls.state === "complete") break;
			if (hls.state === "failed") throw deps.fail(`The HLS encode failed: ${hls.detail}`);
			if (check >= checks) throw deps.fail(`The HLS encode didn't finish within ${env.HLS_WAIT_HOURS || 6} hours; check studio-recording-ingest`);
			await step.sleep(`wait for the HLS encode (${check})`, HLS_POLL);
		}

		const done = await step.do("mark it published", RETRY, () => markPublished(env, plan));
		await step.do("tell David it published", NOTIFY, () =>
			notify(env, `Published: ${plan.reviewTitle} (cut ${plan.version})`, [
				`Cut ${plan.version} of "${plan.reviewTitle}" is published. Nobody else has been told.`,
				`YouTube (Unlisted): https://www.youtube.com/watch?v=${done?.youtube_id ?? "?"}`,
				`HLS: ${done?.stream_url ?? "?"}`,
				...(done?.error ? [done.error] : []),
				`Review: ${reviewUrl}`,
				"It isn't on rawkode.academy yet: releasing it there is a separate step.",
			]),
		);
	} catch (error) {
		const message = error instanceof Error ? error.message : String(error);
		const recorded = await step.do("record the failure", RETRY, () => markFailed(env, params, message));
		if (recorded) {
			await step.do("tell David it failed", NOTIFY, () =>
				notify(env, `Publishing failed: ${params.reviewId}`, [`Publishing ${params.reviewId} (attempt ${params.attempt}) failed: ${message}`, `Retry from the review page once it's fixed: ${reviewUrl}`]),
			);
		}
		throw error;
	}
}

/** Starts a workflow for each publication waiting in the outbox. */
export async function dispatch(env: { DB: D1Database; PUBLISH: { create(options: { id: string; params: Params }): Promise<unknown>; get(id: string): Promise<unknown> } }) {
	const { results } = await env.DB.prepare(
		"SELECT review_id, attempt FROM review_publications WHERE status = 'queued' ORDER BY queued_at LIMIT 10",
	).all<{ review_id: string; attempt: number }>();
	const started: string[] = [];
	for (const row of results) {
		const id = `publish-${row.review_id}-${row.attempt}`;
		try {
			await env.PUBLISH.create({ id, params: { reviewId: row.review_id, attempt: row.attempt } });
		} catch (error) {
			// An earlier tick created it and didn't get to record it.
			await env.PUBLISH.get(id).catch(() => {
				throw error;
			});
		}
		await env.DB.prepare(
			"UPDATE review_publications SET status = 'running', workflow_id = ?3, started_at = COALESCE(started_at, ?4), updated_at = ?4 WHERE review_id = ?1 AND attempt = ?2 AND status = 'queued'",
		)
			.bind(row.review_id, row.attempt, id, seconds())
			.run();
		started.push(id);
	}
	return started;
}
