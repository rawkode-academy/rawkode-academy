import assert from "node:assert/strict";
import { test } from "node:test";
import { DraftsNotConfigured, draftKey, headDraft, playUrl, reviewIdFor, uploadUrl } from "../src/lib/drafts.ts";
import { presign, uriEncode } from "../src/lib/presign.ts";

test("presign matches AWS's published SigV4 query-string example", async () => {
	// https://docs.aws.amazon.com/AmazonS3/latest/API/sigv4-query-string-auth.html
	const url = await presign({
		method: "GET",
		host: "examplebucket.s3.amazonaws.com",
		path: "/test.txt",
		region: "us-east-1",
		accessKeyId: "AKIAIOSFODNN7EXAMPLE",
		secretAccessKey: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
		expiresInSeconds: 86400,
		now: new Date("2013-05-24T00:00:00Z"),
	});
	assert.equal(
		url,
		"https://examplebucket.s3.amazonaws.com/test.txt?X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Credential=AKIAIOSFODNN7EXAMPLE%2F20130524%2Fus-east-1%2Fs3%2Faws4_request&X-Amz-Date=20130524T000000Z&X-Amz-Expires=86400&X-Amz-SignedHeaders=host&X-Amz-Signature=aeeed9bbccd4d02ee5c0109b86d86835f995330da4c265957d157751f604d404",
	);
});

test("uriEncode leaves only RFC 3986 unreserved characters", () => {
	assert.equal(uriEncode("a-b_c.d~e"), "a-b_c.d~e");
	assert.equal(uriEncode("a b/c!*'()"), "a%20b%2Fc%21%2A%27%28%29");
});

const env = {
	R2_ACCOUNT_ID: "0aeb879de8e3cdde5fb3d413025222ce",
	DRAFTS_BUCKET: "rawkode-academy-review-drafts",
	DRAFTS_READ_ACCESS_KEY_ID: "read-id",
	DRAFTS_READ_SECRET_ACCESS_KEY: "read-secret",
	DRAFTS_WRITE_ACCESS_KEY_ID: "write-id",
	DRAFTS_WRITE_SECRET_ACCESS_KEY: "write-secret",
};
const now = new Date("2026-11-30T12:00:00Z");

test("cuts are keyed by review and version, and ids stay plain", () => {
	assert.equal(draftKey("datum-iu28tk3y7hmtdt4qzomt4fy9", 1), "reviews/datum-iu28tk3y7hmtdt4qzomt4fy9/v1.mp4");
	assert.throws(() => draftKey("../etc", 1));
	assert.throws(() => draftKey("datum-x", 0));
	assert.equal(reviewIdFor("iu28tk3y7hmtdt4qzomt4fy9"), "iu28tk3y7hmtdt4qzomt4fy9");
	assert.throws(() => reviewIdFor("a/b"));
});

test("playback URLs are read-only, for one object in the private bucket, and lapse in five minutes", async () => {
	const signed = await playUrl(env, "reviews/datum-x/v2.mp4", now);
	const url = new URL(signed.url);
	assert.equal(url.host, "0aeb879de8e3cdde5fb3d413025222ce.r2.cloudflarestorage.com");
	assert.equal(url.pathname, "/rawkode-academy-review-drafts/reviews/datum-x/v2.mp4");
	assert.equal(url.searchParams.get("X-Amz-Expires"), "300");
	assert.match(url.searchParams.get("X-Amz-Credential")!, /^read-id\/20261130\/auto\/s3\/aws4_request$/);
	assert.equal(signed.expiresAt, "2026-11-30T12:05:00.000Z");
});

test("upload URLs use the write token and pin the content type", async () => {
	const signed = await uploadUrl(env, "reviews/datum-x/v3.mp4", now);
	const url = new URL(signed.url);
	assert.match(url.searchParams.get("X-Amz-Credential")!, /^write-id\//);
	assert.equal(url.searchParams.get("X-Amz-SignedHeaders"), "content-type;host");
	assert.deepEqual(signed.headers, { "Content-Type": "video/mp4" });
});

test("missing credentials say so rather than signing with nothing", async () => {
	await assert.rejects(playUrl({ ...env, DRAFTS_READ_SECRET_ACCESS_KEY: undefined }, "reviews/x/v1.mp4"), DraftsNotConfigured);
	await assert.rejects(uploadUrl({ ...env, DRAFTS_WRITE_ACCESS_KEY_ID: "" }, "reviews/x/v1.mp4"), DraftsNotConfigured);
});

test("headDraft reports an upload's size, or that there is none", async () => {
	const seen: string[] = [];
	const found = await headDraft(env, "reviews/x/v1.mp4", async (input, init) => {
		seen.push(`${init?.method} ${new URL(String(input)).pathname}`);
		return new Response(null, { status: 200, headers: { "content-length": "1048576", "content-type": "video/mp4" } });
	});
	assert.deepEqual(found, { size: 1048576, contentType: "video/mp4" });
	assert.deepEqual(seen, ["HEAD /rawkode-academy-review-drafts/reviews/x/v1.mp4"]);
	assert.equal(await headDraft(env, "reviews/x/v1.mp4", async () => new Response(null, { status: 404 })), null);
});

import { FINGERPRINT_CONTENT_TYPE, fingerprintKey, readFingerprint } from "../src/lib/drafts.ts";

test("a cut's fingerprint lives beside it and is read with a signed GET", async () => {
	assert.equal(fingerprintKey("abc", 3), "reviews/abc/v3.fp");
	assert.equal(FINGERPRINT_CONTENT_TYPE, "application/octet-stream");
	const signed = {
		R2_ACCOUNT_ID: "acct",
		DRAFTS_BUCKET: "bucket",
		DRAFTS_READ_ACCESS_KEY_ID: "id",
		DRAFTS_READ_SECRET_ACCESS_KEY: "secret",
	};
	let requested = "";
	const found = await readFingerprint(signed, "reviews/abc/v3.fp", (async (url: string) => {
		requested = url;
		return new Response(new Uint8Array([1, 2, 3]));
	}) as unknown as typeof fetch);
	assert.deepEqual([...found!], [1, 2, 3]);
	assert.match(requested, /^https:\/\/acct\.r2\.cloudflarestorage\.com\/bucket\/reviews\/abc\/v3\.fp\?X-Amz-/);
	assert.equal(await readFingerprint(signed, "reviews/abc/v4.fp", (async () => new Response(null, { status: 404 })) as unknown as typeof fetch), null);
});

test("presign signs a session token into the URL, for temporary credentials", async () => {
	const url = await presign({ method: "GET", host: "h.example", path: "/b/k", region: "auto", accessKeyId: "id", secretAccessKey: "secret", sessionToken: "tok/en=", expiresInSeconds: 60, now: new Date("2026-12-08T00:00:00Z") });
	assert.match(url, /[?&]X-Amz-Security-Token=tok%2Fen%3D&/);
});
