import assert from "node:assert/strict";
import { test } from "node:test";
import dispatcher, { JOB_URL_SECONDS, cutFromNotification, dispatchCut, googleAccessToken, type Env } from "../fingerprinter/dispatch.ts";

const pem = async () => {
	const pair = await crypto.subtle.generateKey({ name: "RSASSA-PKCS1-v1_5", modulusLength: 2048, publicExponent: new Uint8Array([1, 0, 1]), hash: "SHA-256" }, true, ["sign", "verify"]);
	const der = new Uint8Array(await crypto.subtle.exportKey("pkcs8", pair.privateKey));
	return { pair, text: `-----BEGIN PRIVATE KEY-----\n${btoa(String.fromCharCode(...der))}\n-----END PRIVATE KEY-----\n` };
};

const environment = async (existing: string[] = []): Promise<Env> => {
	const { text } = await pem();
	return {
		DRAFTS: { head: async (key: string) => (existing.includes(key) ? ({ key } as R2Object) : null) } as unknown as R2Bucket,
		GCP_SERVICE_ACCOUNT_JSON: { get: async () => JSON.stringify({ client_email: "job@example.iam.gserviceaccount.com", private_key: text }) },
		GCP_PROJECT_ID: "proj",
		GCP_REGION: "europe-west2",
		GCP_FINGERPRINT_JOB: "collab-fingerprint-job",
		R2_ACCOUNT_ID: "acct",
		DRAFTS_BUCKET: "bucket",
		DRAFTS_READ_ACCESS_KEY_ID: "read-id",
		DRAFTS_READ_SECRET_ACCESS_KEY: "read-secret",
		DRAFTS_WRITE_ACCESS_KEY_ID: "write-id",
		DRAFTS_WRITE_SECRET_ACCESS_KEY: "write-secret",
	};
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

test("googleAccessToken signs a verifiable RS256 assertion", async () => {
	const { pair, text } = await pem();
	let form: URLSearchParams | undefined;
	const token = await googleAccessToken(
		{ client_email: "sa@example.iam.gserviceaccount.com", private_key: text },
		(async (_url: string, init: RequestInit) => {
			form = init.body as URLSearchParams;
			return Response.json({ access_token: "ya29.token" });
		}) as unknown as typeof fetch,
		Date.UTC(2026, 11, 8),
	);
	assert.equal(token, "ya29.token");
	assert.equal(form!.get("grant_type"), "urn:ietf:params:oauth:grant-type:jwt-bearer");
	const [header, claim, signature] = form!.get("assertion")!.split(".") as [string, string, string];
	const decode = (s: string) => JSON.parse(atob(s.replace(/-/g, "+").replace(/_/g, "/")));
	assert.equal(decode(header).alg, "RS256");
	assert.equal(decode(claim).iss, "sa@example.iam.gserviceaccount.com");
	assert.equal(decode(claim).scope, "https://www.googleapis.com/auth/cloud-platform");
	const bytes = Uint8Array.from(atob(signature.replace(/-/g, "+").replace(/_/g, "/").padEnd(Math.ceil(signature.length / 4) * 4, "=")), (c) => c.charCodeAt(0));
	assert.ok(await crypto.subtle.verify("RSASSA-PKCS1-v1_5", pair.publicKey, bytes, new TextEncoder().encode(`${header}.${claim}`)));
});

test("dispatchCut runs the job with a read URL for the cut and a write URL for its fingerprint", async () => {
	const env = await environment();
	const calls: { url: string; body?: string; auth?: string }[] = [];
	const request = (async (url: string, init?: RequestInit) => {
		calls.push({ url, body: typeof init?.body === "string" ? init.body : undefined, auth: (init?.headers as Record<string, string> | undefined)?.Authorization });
		return url.includes("oauth2") ? Response.json({ access_token: "tok" }) : Response.json({ name: "operations/1" });
	}) as unknown as typeof fetch;
	assert.equal(await dispatchCut(env, { key: "reviews/abc/v2.mp4", reviewId: "abc", version: 2 }, request), "started");
	const run = calls.find((c) => new URL(c.url).host === "run.googleapis.com")!;
	assert.equal(run.url, "https://run.googleapis.com/v2/projects/proj/locations/europe-west2/jobs/collab-fingerprint-job:run");
	assert.equal(run.auth, "Bearer tok");
	const vars = Object.fromEntries(JSON.parse(run.body!).overrides.containerOverrides[0].env.map((e: { name: string; value: string }) => [e.name, e.value]));
	const source = new URL(vars.FINGERPRINT_SOURCE_URL);
	const target = new URL(vars.FINGERPRINT_TARGET_URL);
	assert.equal(source.pathname, "/bucket/reviews/abc/v2.mp4");
	assert.equal(target.pathname, "/bucket/reviews/abc/v2.fp");
	assert.equal(source.searchParams.get("X-Amz-Expires"), String(JOB_URL_SECONDS));
	assert.ok(source.searchParams.get("X-Amz-Credential")!.startsWith("read-id/"));
	assert.ok(target.searchParams.get("X-Amz-Credential")!.startsWith("write-id/"));
	assert.equal(target.searchParams.get("X-Amz-SignedHeaders"), "content-type;host");
});

test("a cut that already has a fingerprint is skipped, and a Cloud Run failure is an error", async () => {
	const done = await environment(["reviews/abc/v2.fp"]);
	assert.equal(await dispatchCut(done, { key: "reviews/abc/v2.mp4", reviewId: "abc", version: 2 }, (async () => assert.fail("no request expected")) as unknown as typeof fetch), "skipped");
	const env = await environment();
	const refuse = (async (url: string) => (url.includes("oauth2") ? Response.json({ access_token: "t" }) : new Response("denied", { status: 403 }))) as unknown as typeof fetch;
	await assert.rejects(dispatchCut(env, { key: "reviews/abc/v2.mp4", reviewId: "abc", version: 2 }, refuse), /jobs\.run failed: 403/);
});

test("the queue consumer acks what it handled and what it ignores, and retries a failure", async () => {
	const env = await environment();
	const outcomes: string[] = [];
	const message = (body: unknown) => ({ body, ack: () => outcomes.push("ack"), retry: () => outcomes.push("retry") });
	const realFetch = globalThis.fetch;
	globalThis.fetch = (async () => new Response("down", { status: 503 })) as unknown as typeof fetch;
	try {
		await dispatcher.queue({ messages: [message({ action: "PutObject", object: { key: "reviews/abc/v1.fp" } }), message({ action: "PutObject", object: { key: "reviews/abc/v1.mp4" } })] } as unknown as MessageBatch<unknown>, env);
	} finally {
		globalThis.fetch = realFetch;
	}
	assert.deepEqual(outcomes, ["ack", "retry"]);
});
