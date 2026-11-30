import { afterAll, beforeAll, beforeEach, describe, expect, it } from "bun:test";
import { readdir, readFile } from "node:fs/promises";
import { join } from "node:path";
import { Miniflare } from "miniflare";
import { assertReadyMarker, assertReadyMarkerPathContract, createReadyMarkerKey } from "../../studio-recording-ingest/src/contracts.js";
import { type Bucket, type PublishEnv, type Step, type UploadResult, dispatch, loadPlan, publish, youtubeRequestId } from "../src/publish.js";

// collaboration-reviews owns the database; its migrations make the tables.
const MIGRATIONS = join(import.meta.dir, "../../collaboration-reviews/data-model/migrations");

let mf: Miniflare;
let DB: D1Database;
beforeAll(async () => {
	mf = new Miniflare({ modules: true, script: "export default { fetch: () => new Response() }", compatibilityDate: "2025-04-05", d1Databases: { DB: crypto.randomUUID() } });
	DB = (await mf.getD1Database("DB")) as unknown as D1Database;
});
afterAll(() => mf.dispose());

const exec = async (sql: string) => {
	for (const statement of sql.split("--> statement-breakpoint").map((s) => s.trim()).filter(Boolean)) await DB.prepare(statement).run();
};

beforeEach(async () => {
	for (const table of ["review_publications", "review_approvals", "review_versions", "review_comments", "reviews"]) await DB.prepare(`DROP TABLE IF EXISTS ${table}`).run();
	for (const file of (await readdir(MIGRATIONS)).filter((f) => f.endsWith(".sql")).sort()) await exec(await readFile(join(MIGRATIONS, file), "utf8"));
});

const REVIEW = "datum-iu28tk3y7hmtdt4qzomt4fy9";
const VIDEO = "iu28tk3y7hmtdt4qzomt4fy9";
const SIZE = 4096;

// An approved cut 2 of a review, queued and picked up as attempt 1.
async function approved(options: { sides?: ("partner" | "staff")[]; state?: string; status?: string } = {}) {
	await exec(`INSERT INTO reviews (id, collaborator_id, organization_id, video_id, title, video_url, state, draft_version, due_at, created_at, approved_version, youtube_title, youtube_description, youtube_playlist_id)
		VALUES ('${REVIEW}', 'datum', 'datum', '${VIDEO}', 'Ask Datum Questions in Plain English', '', '${options.state ?? "approved"}', 2, 0, 0, 2,
		'Ask Datum Questions in Plain English | datumctl assistant | Edge Computing with Datum Cloud', 'Something''s broken.', 'PLLhUzhQuYhE0')`);
	for (const v of [1, 2]) await exec(`INSERT INTO review_versions (review_id, version, storage_key, size_bytes, delivered_at, delivered_by) VALUES ('${REVIEW}', ${v}, 'reviews/${REVIEW}/v${v}.mp4', ${SIZE}, 0, 'rawkode')`);
	for (const side of options.sides ?? ["partner", "staff"]) await exec(`INSERT INTO review_approvals VALUES ('${REVIEW}', 2, '${side}', 'u-${side}', '${side}', 0)`);
	await exec(`INSERT INTO review_publications (review_id, video_id, version, status, attempt, queued_at, updated_at) VALUES ('${REVIEW}', '${VIDEO}', 2, '${options.status ?? "running"}', 1, 0, 0)`);
}

class FakeBucket implements Bucket {
	objects = new Map<string, { bytes: Uint8Array; etag: string; contentType?: string }>();
	puts: string[] = [];
	async head(key: string) {
		const o = this.objects.get(key);
		return o ? { size: o.bytes.byteLength, etag: o.etag } : null;
	}
	async get(key: string) {
		const o = this.objects.get(key);
		if (!o) return null;
		return { size: o.bytes.byteLength, etag: o.etag, body: new Response(o.bytes).body!, text: async () => new TextDecoder().decode(o.bytes) };
	}
	async put(key: string, value: ReadableStream | string, options?: { httpMetadata?: { contentType?: string } }) {
		const bytes = typeof value === "string" ? new TextEncoder().encode(value) : new Uint8Array(await new Response(value).arrayBuffer());
		const etag = `etag-${this.puts.length + 1}`;
		this.objects.set(key, { bytes, etag, contentType: options?.httpMetadata?.contentType });
		this.puts.push(key);
		return { size: bytes.byteLength, etag };
	}
	setJson(key: string, value: unknown) {
		this.objects.set(key, { bytes: new TextEncoder().encode(JSON.stringify(value)), etag: "x" });
	}
}

class Permanent extends Error {}

function harness() {
	const drafts = new FakeBucket();
	const content = new FakeBucket();
	drafts.objects.set(`reviews/${REVIEW}/v2.mp4`, { bytes: new Uint8Array(SIZE).fill(7), etag: "draft" });
	drafts.objects.set(`reviews/${REVIEW}/v1.mp4`, { bytes: new Uint8Array(SIZE).fill(1), etag: "draft-1" });
	const uploads: Record<string, unknown>[] = [];
	const youtube: UploadResult[] = [];
	const mail: { subject: string; to: string }[] = [];
	const env: PublishEnv = {
		DB,
		DRAFTS: drafts,
		CONTENT: content,
		YOUTUBE: {
			async upload(input) {
				uploads.push(input as Record<string, unknown>);
				return youtube.shift() ?? { status: "uploaded", youtubeId: "abcdefghijk", playlistItemId: "item" };
			},
		},
		EMAIL: {
			async sendServiceEmail(options) {
				const o = options as { recipient: { email: string }; content: { subject: string } };
				mail.push({ subject: o.content.subject, to: o.recipient.email });
				return { success: true };
			},
		},
		CONTENT_BUCKET: "rawkode-academy-content",
		CONTENT_ORIGIN: "https://content.rawkode.academy",
		PORTAL_ORIGIN: "https://collaborate.rawkode.academy",
		NOTIFY_EMAIL: "david@example.test",
		HLS_WAIT_HOURS: "1",
	};
	const steps: string[] = [];
	// The ingest's encode, advanced each time the workflow sleeps on it.
	const encode = { progress: ["running", "complete"] as string[], recordingId: "", outputs: ["original.mkv", "original.mp3", "stream.m3u8"] };
	const step: Step = {
		async do(name, _config, run) {
			steps.push(name);
			return run();
		},
		async sleep(name) {
			steps.push(name);
			const next = encode.progress.shift();
			if (next) content.setJson(`videos/${VIDEO}/transcode-status.json`, { status: next, recordingId: encode.recordingId });
			// The transcoding job leaves the same files as every other Academy video.
			if (next === "complete") for (const file of encode.outputs) content.objects.set(`videos/${VIDEO}/${file}`, { bytes: new Uint8Array(1), etag: file });
		},
		async sleepUntil(name) {
			steps.push(name);
		},
	};
	const deps = { fail: (message: string) => new Permanent(message), fixedLength: (body: ReadableStream) => body };
	const row = () => DB.prepare("SELECT * FROM review_publications WHERE review_id = ?1").bind(REVIEW).first<Record<string, any>>();
	const state = async () => (await DB.prepare("SELECT state FROM reviews WHERE id = ?1").bind(REVIEW).first<{ state: string }>())?.state;
	return { env, drafts, content, uploads, youtube, mail, steps, encode, step, deps, row, state };
}

describe("publishing an approved cut", () => {
	it("copies the approved cut, hands it to the ingest, uploads it Unlisted, waits for HLS, marks it published and tells David", async () => {
		await approved();
		const h = harness();
		const plan = await loadPlan(h.env, { reviewId: REVIEW, attempt: 1 }, h.deps);
		h.encode.recordingId = plan.recordingId;
		await publish(h.env, h.step, h.deps, { reviewId: REVIEW, attempt: 1 });

		// The approved cut (v2), not cut 1, under the ingest path, one recording per review and cut.
		expect(plan.recordingId).toBe(`${REVIEW}-v2`);
		const source = `studio/recordings/collaboration-reviews/${plan.recordingId}/source.mp4`;
		expect([...h.content.objects.get(source)!.bytes.slice(0, 2)]).toEqual([7, 7]);
		expect(h.content.objects.get(source)!.contentType).toBe("video/mp4");

		// ready.json follows the ingest contract, with the copy's ETag.
		const markerKey = `studio/recordings/collaboration-reviews/${plan.recordingId}/ready.json`;
		const marker = JSON.parse(new TextDecoder().decode(h.content.objects.get(markerKey)!.bytes));
		assertReadyMarker(marker);
		expect(() => assertReadyMarkerPathContract(marker, createReadyMarkerKey(marker))).not.toThrow();
		expect(marker).toMatchObject({ videoId: VIDEO, sourceKey: source, sourceEtag: h.content.objects.get(source)!.etag, sourceFormat: "mp4", outputPrefix: `videos/${VIDEO}/`, sourceBucket: "rawkode-academy-content" });

		expect(h.uploads).toEqual([
			{
				requestId: `review-${REVIEW}-v2`,
				videoId: VIDEO,
				sourceKey: source,
				sizeBytes: SIZE,
				title: "Ask Datum Questions in Plain English | datumctl assistant | Edge Computing with Datum Cloud",
				description: "Something's broken.",
				privacy: "unlisted",
				playlistId: "PLLhUzhQuYhE0",
			},
		]);
		expect(await h.row()).toMatchObject({
			status: "published",
			hls_status: "complete",
			youtube_status: "uploaded",
			youtube_id: "abcdefghijk",
			stream_url: `https://content.rawkode.academy/videos/${VIDEO}/stream.m3u8`,
			error: null,
		});
		expect(await h.state()).toBe("published");
		expect(h.mail).toEqual([{ subject: "Published: Ask Datum Questions in Plain English (cut 2)", to: "david@example.test" }]);
	});

	it("never publishes a cut both sides didn't approve", async () => {
		await approved({ sides: ["staff"] });
		const h = harness();
		await expect(publish(h.env, h.step, h.deps, { reviewId: REVIEW, attempt: 1 })).rejects.toThrow("isn't approved by both sides");
		expect(h.content.puts).toEqual([]);
		expect(h.uploads).toEqual([]);
		expect(await h.row()).toMatchObject({ status: "failed", error: `Cut 2 of ${REVIEW} isn't approved by both sides` });
		expect(h.mail.map((m) => m.subject)).toEqual([`Publishing failed: ${REVIEW}`]);
	});

	it("refuses to encode a video id twice, without writing anything", async () => {
		await approved();
		const h = harness();
		h.content.setJson(`videos/${VIDEO}/transcode-status.json`, { status: "complete", recordingId: "someone-else" });
		await expect(publish(h.env, h.step, h.deps, { reviewId: REVIEW, attempt: 1 })).rejects.toThrow("already has a recording (someone-else); a video id is encoded once");
		expect(h.content.puts.filter((k) => k.endsWith("ready.json"))).toEqual([]);
		expect(h.uploads).toEqual([]);
		expect((await h.row())?.status).toBe("failed");
		expect(await h.state()).toBe("approved");

		const g = harness();
		await exec(`UPDATE review_publications SET status = 'running', attempt = 1 WHERE review_id = '${REVIEW}'`);
		g.content.objects.set(`videos/${VIDEO}/stream.m3u8`, { bytes: new Uint8Array(1), etag: "s" });
		await expect(publish(g.env, g.step, g.deps, { reviewId: REVIEW, attempt: 1 })).rejects.toThrow("already has a stream");
	});

	it("resumes a retried publication without copying, handing off or uploading again", async () => {
		await approved();
		const h = harness();
		h.youtube.push({ status: "failed", code: "google_api_error", message: "upload refused" });
		await expect(publish(h.env, h.step, h.deps, { reviewId: REVIEW, attempt: 1 })).rejects.toThrow("YouTube refused the upload: upload refused");
		const failed = await h.row();
		expect(failed).toMatchObject({ status: "failed", youtube_status: "failed" });
		const putsBefore = h.content.puts.length;

		// Staff retry: the publication is queued again as attempt 2 and dispatched.
		await exec(`UPDATE review_publications SET status = 'queued', attempt = attempt + 1, error = NULL WHERE review_id = '${REVIEW}'`);
		const created: string[] = [];
		await dispatch({ DB, PUBLISH: { create: async ({ id }) => void created.push(id), get: async () => ({}) } });
		expect(created).toEqual([`publish-${REVIEW}-2`]);
		h.encode.recordingId = failed!.recording_id;
		await publish(h.env, h.step, h.deps, { reviewId: REVIEW, attempt: 2 });
		expect(h.content.puts.length).toBe(putsBefore);
		expect(h.uploads.map((u) => u.requestId)).toEqual([youtubeRequestId({ reviewId: REVIEW, version: 2 }), youtubeRequestId({ reviewId: REVIEW, version: 2 })]);
		expect((await h.row())?.status).toBe("published");

		// An instance of a superseded attempt changes nothing.
		await expect(publish(h.env, h.step, h.deps, { reviewId: REVIEW, attempt: 1 })).rejects.toThrow("was superseded");
		expect((await h.row())?.status).toBe("published");
	});

	it("waits out YouTube's quota instead of failing", async () => {
		await approved();
		const h = harness();
		const plan = await loadPlan(h.env, { reviewId: REVIEW, attempt: 1 }, h.deps);
		h.encode.recordingId = plan.recordingId;
		h.youtube.push({ status: "deferred", retryAt: "2026-12-01T08:01:00Z", reason: "quota" });
		await publish(h.env, h.step, h.deps, { reviewId: REVIEW, attempt: 1 });
		expect(h.steps).toContain("wait for YouTube's quota (1)");
		expect(h.steps).toContain("upload to YouTube (2)");
		expect((await h.row())?.status).toBe("published");
	});

	it("shows staff YouTube's warning when it didn't make the upload Unlisted", async () => {
		await approved();
		const h = harness();
		h.encode.recordingId = (await loadPlan(h.env, { reviewId: REVIEW, attempt: 1 }, h.deps)).recordingId;
		h.youtube.push({ status: "uploaded", youtubeId: "abcdefghijk", playlistItemId: null, warning: "YouTube made it private, not unlisted" });
		await publish(h.env, h.step, h.deps, { reviewId: REVIEW, attempt: 1 });
		expect((await h.row())?.error).toBe("Warning: YouTube made it private, not unlisted");
	});

	it("publishes only into a cuid2 video's folder, and only once original.mkv, original.mp3 and stream.m3u8 are there", async () => {
		await approved();
		await exec(`UPDATE reviews SET video_id = 'ep06' WHERE id = '${REVIEW}'`);
		const h = harness();
		await expect(publish(h.env, h.step, h.deps, { reviewId: REVIEW, attempt: 1 })).rejects.toThrow("ep06 isn't an Academy video id (cuid2)");
		expect(h.content.puts).toEqual([]);

		await exec(`UPDATE reviews SET video_id = '${VIDEO}' WHERE id = '${REVIEW}'`);
		await exec(`UPDATE review_publications SET status = 'running', attempt = 2 WHERE review_id = '${REVIEW}'`);
		const g = harness();
		g.encode.recordingId = `${REVIEW}-v2`;
		g.encode.outputs = ["stream.m3u8"];
		await expect(publish(g.env, g.step, g.deps, { reviewId: REVIEW, attempt: 2 })).rejects.toThrow(`videos/${VIDEO}/ has no original.mkv, original.mp3`);
		expect(await g.state()).toBe("approved");
	});

	it("fails when the encode fails or never finishes", async () => {
		await approved();
		const h = harness();
		h.encode.recordingId = (await loadPlan(h.env, { reviewId: REVIEW, attempt: 1 }, h.deps)).recordingId;
		h.encode.progress = ["failed"];
		await expect(publish(h.env, h.step, h.deps, { reviewId: REVIEW, attempt: 1 })).rejects.toThrow("The HLS encode failed");
		expect(await h.state()).toBe("approved");

		// Retried, but the encode never reports back: it gives up after HLS_WAIT_HOURS.
		await exec(`UPDATE review_publications SET status = 'running', attempt = 2 WHERE review_id = '${REVIEW}'`);
		h.content.objects.delete(`videos/${VIDEO}/transcode-status.json`);
		h.encode.progress = [];
		await expect(publish(h.env, h.step, h.deps, { reviewId: REVIEW, attempt: 2 })).rejects.toThrow("didn't finish within 1 hours");
		expect(h.steps.filter((name) => name.startsWith("check the HLS encode")).length).toBeGreaterThanOrEqual(30);
	});
});

describe("dispatch", () => {
	it("starts one workflow per queued publication and marks it running, even if an earlier tick created it", async () => {
		await approved({ status: "queued" });
		const created: string[] = [];
		await dispatch({
			DB,
			PUBLISH: {
				create: async ({ id }) => {
					created.push(id);
					throw new Error("instance already exists");
				},
				get: async () => ({}),
			},
		});
		const row = await DB.prepare("SELECT status, workflow_id FROM review_publications").first();
		expect(row).toEqual({ status: "running", workflow_id: `publish-${REVIEW}-1` });
		expect(await dispatch({ DB, PUBLISH: { create: async () => ({}), get: async () => ({}) } })).toEqual([]);
	});
});
