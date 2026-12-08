import assert from "node:assert/strict";
import { test } from "node:test";
import dispatcher, { JOB_URL_SECONDS, cutFromNotification, dispatchCut, type Env } from "../fingerprinter/dispatch.ts";

type Run = { name: string; source: string; target?: string; audioTarget?: string };

/** A drafts bucket and a container namespace. A container "stores" its fingerprint unless told to fail. */
const environment = (options: { existing?: string[]; fail?: boolean; error?: Error } = {}): { env: Env; runs: Run[]; stored: Set<string> } => {
	const stored = new Set(options.existing ?? []);
	const runs: Run[] = [];
	const env = {
		DRAFTS: { head: async (key: string) => (stored.has(key) ? ({ key } as R2Object) : null) } as unknown as R2Bucket,
		FINGERPRINTER: {
			idFromName: (name: string) => name,
			get: (name: string) => ({
				fingerprint: async (urls: { source: string; target?: string; audioTarget?: string }) => {
					runs.push({ name, ...urls });
					if (options.error) throw options.error;
					if (!options.fail) for (const url of [urls.target, urls.audioTarget]) if (url) stored.add(new URL(url).pathname.replace("/bucket/", ""));
				},
			}),
		} as unknown as Env["FINGERPRINTER"],
		R2_ACCOUNT_ID: "acct",
		DRAFTS_BUCKET: "bucket",
		DRAFTS_READ_ACCESS_KEY_ID: "read-id",
		DRAFTS_READ_SECRET_ACCESS_KEY: "read-secret",
		DRAFTS_WRITE_ACCESS_KEY_ID: "write-id",
		DRAFTS_WRITE_SECRET_ACCESS_KEY: "write-secret",
	} as Env;
	return { env, runs, stored };
};

test("only the creation of a cut starts a job", () => {
	const event = (action: string, key: string) => ({ account: "a", action, bucket: "b", object: { key, size: 1, eTag: "e" } });
	assert.deepEqual(cutFromNotification(event("PutObject", "reviews/abc-1/v3.mp4")), { reviewId: "abc-1", version: 3, key: "reviews/abc-1/v3.mp4" });
	assert.ok(cutFromNotification(event("CompleteMultipartUpload", "reviews/x/v12.mp4")));
	assert.equal(cutFromNotification(event("DeleteObject", "reviews/abc/v3.mp4")), null);
	assert.equal(cutFromNotification(event("PutObject", "reviews/abc/v3.fp")), null); // our own output
	assert.equal(cutFromNotification(event("PutObject", "reviews/abc/v0.mp4")), null);
	assert.equal(cutFromNotification(event("PutObject", "reviews/../v1.mp4")), null);
	assert.equal(cutFromNotification(event("PutObject", "other/abc/v1.mp4")), null);
	assert.equal(cutFromNotification(null), null);
	assert.equal(cutFromNotification({ action: "PutObject", object: {} }), null);
});

test("dispatchCut runs the container with a read URL for the cut and a write URL for its fingerprint", async () => {
	const { env, runs } = environment();
	assert.equal(await dispatchCut(env, { key: "reviews/abc/v2.mp4", reviewId: "abc", version: 2 }), "fingerprinted");
	assert.equal(runs.length, 1);
	assert.equal(runs[0]!.name, "reviews/abc/v2.mp4");
	const source = new URL(runs[0]!.source);
	const target = new URL(runs[0]!.target!);
	assert.equal(source.pathname, "/bucket/reviews/abc/v2.mp4");
	assert.equal(target.pathname, "/bucket/reviews/abc/v2.fp");
	assert.equal(new URL(runs[0]!.audioTarget!).pathname, "/bucket/reviews/abc/v2.afp");
	assert.equal(source.searchParams.get("X-Amz-Expires"), String(JOB_URL_SECONDS));
	assert.ok(source.searchParams.get("X-Amz-Credential")!.startsWith("read-id/"));
	assert.ok(target.searchParams.get("X-Amz-Credential")!.startsWith("write-id/"));
	assert.equal(target.searchParams.get("X-Amz-SignedHeaders"), "content-type;host");
});

test("only what is missing is asked for: a cut with a picture fingerprint but no sound one gets just the sound", async () => {
	const { env, runs } = environment({ existing: ["reviews/abc/v2.fp"] });
	assert.equal(await dispatchCut(env, { key: "reviews/abc/v2.mp4", reviewId: "abc", version: 2 }), "fingerprinted");
	assert.equal(runs[0]!.target, undefined);
	assert.equal(new URL(runs[0]!.audioTarget!).pathname, "/bucket/reviews/abc/v2.afp");
});

test("a cut that has both fingerprints is skipped; a container that stores nothing, or fails, is an error", async () => {
	const done = environment({ existing: ["reviews/abc/v2.fp", "reviews/abc/v2.afp"] });
	assert.equal(await dispatchCut(done.env, { key: "reviews/abc/v2.mp4", reviewId: "abc", version: 2 }), "skipped");
	assert.equal(done.runs.length, 0);
	await assert.rejects(dispatchCut(environment({ fail: true }).env, { key: "reviews/abc/v2.mp4", reviewId: "abc", version: 2 }), /without storing the picture fingerprint/);
	await assert.rejects(dispatchCut(environment({ error: new Error("container errored") }).env, { key: "reviews/abc/v2.mp4", reviewId: "abc", version: 2 }), /container errored/);
});

test("the queue consumer acks what it handled and what it ignores, and retries a failure", async () => {
	const { env } = environment({ fail: true });
	const outcomes: string[] = [];
	const message = (body: unknown) => ({ body, ack: () => outcomes.push("ack"), retry: () => outcomes.push("retry") });
	await dispatcher.queue(
		{ messages: [message({ action: "PutObject", object: { key: "reviews/abc/v1.fp" } }), message({ action: "PutObject", object: { key: "reviews/abc/v1.mp4" } })] } as unknown as MessageBatch<unknown>,
		env,
	);
	assert.deepEqual(outcomes, ["ack", "retry"]);
});
