import assert from "node:assert/strict";
import { test } from "node:test";
import { type Permissions } from "../src/contracts.ts";
import { handleGateway, MAX_SINGLE_PUT, type JobReport } from "../src/gateway.ts";
import { FakeBucket } from "./fake-bucket.ts";

const permissions: Permissions = { read: ["in/source.bin"], writeKeys: ["out/one.mp3"], writePrefixes: ["videos/v1/"] };

const setup = () => {
	const bucket = new FakeBucket();
	bucket.seed("in/source.bin", Buffer.from("0123456789"), "application/octet-stream");
	bucket.seed("other/secret.txt", "nope");
	const reports: JobReport[] = [];
	const call = (path: string, init: RequestInit = {}) => handleGateway(new Request(`http://content.r2${path}`, init), { bucket, permissions, finished: async (r) => void reports.push(r) });
	return { bucket, reports, call };
};

test("reads the source, whole and by range, as R2 does", async () => {
	const { call } = setup();
	const whole = await call("/in/source.bin");
	assert.equal(whole.status, 200);
	assert.equal(whole.headers.get("content-length"), "10");
	assert.equal(whole.headers.get("accept-ranges"), "bytes");
	assert.equal(await whole.text(), "0123456789");

	const part = await call("/in/source.bin", { headers: { range: "bytes=2-4" } });
	assert.equal(part.status, 206);
	assert.equal(part.headers.get("content-range"), "bytes 2-4/10");
	assert.equal(await part.text(), "234");

	const open = await call("/in/source.bin", { headers: { range: "bytes=7-" } });
	assert.equal(open.headers.get("content-range"), "bytes 7-9/10");
	const tail = await call("/in/source.bin", { headers: { range: "bytes=-3" } });
	assert.equal(await tail.text(), "789");
	assert.equal((await call("/in/source.bin", { headers: { range: "bytes=5-2" } })).status, 416);

	const head = await call("/in/source.bin", { method: "HEAD" });
	assert.equal(head.headers.get("content-length"), "10");
	assert.equal((await call("/in/missing.bin")).status, 403, "reading outside the job's keys is refused before the bucket is asked");
});

test("a job may not read or write outside what it was given", async () => {
	const { call, bucket } = setup();
	assert.equal((await call("/other/secret.txt")).status, 403);
	assert.equal((await call("/other/secret.txt", { method: "PUT", body: "x", headers: { "content-length": "1" } })).status, 403);
	assert.equal((await call("/in/source.bin", { method: "PUT", body: "x", headers: { "content-length": "1" } })).status, 403, "the source is read-only");
	assert.equal((await call("/videos/v2/a.ts", { method: "PUT", body: "x", headers: { "content-length": "1" } })).status, 403);
	// The URL parser resolves ".." before the gateway sees it, so this is a write to videos/v2/, which is refused.
	assert.equal((await call("/videos/v1/../v2/a.ts", { method: "PUT", body: "x", headers: { "content-length": "1" } })).status, 403);
	assert.equal((await call("/videos/v1/..%2Fv2%2Fa.ts", { method: "PUT", body: "x", headers: { "content-length": "1" } })).status, 400);
	assert.equal(bucket.objects.get("other/secret.txt")!.bytes.toString(), "nope");
});

test("writes an object with its content type and requires a length", async () => {
	const { call, bucket } = setup();
	const put = await call("/videos/v1/1080p/stream.m3u8", { method: "PUT", body: "#EXTM3U", headers: { "content-type": "application/vnd.apple.mpegurl", "content-length": "7" } });
	assert.equal(put.status, 200);
	assert.equal(bucket.objects.get("videos/v1/1080p/stream.m3u8")!.contentType, "application/vnd.apple.mpegurl");
	assert.equal(bucket.objects.get("videos/v1/1080p/stream.m3u8")!.bytes.toString(), "#EXTM3U");
	const chunked = await call("/videos/v1/a.ts", { method: "PUT", body: new ReadableStream({ start: (c) => (c.enqueue(new Uint8Array(3)), c.close()) }), duplex: "half" } as RequestInit);
	assert.equal(chunked.status, 411);
	const huge = await call("/videos/v1/big.mkv", { method: "PUT", body: "x", headers: { "content-length": String(MAX_SINGLE_PUT + 1) } });
	assert.equal(huge.status, 413);
});

test("a large write goes up in parts and is only visible once complete", async () => {
	const { call, bucket } = setup();
	const started = await call("/videos/v1/original.mkv?uploads", { method: "POST", headers: { "content-type": "video/x-matroska" } });
	const { uploadId } = (await started.json()) as { uploadId: string };
	const one = (await (await call(`/videos/v1/original.mkv?uploadId=${uploadId}&partNumber=1`, { method: "PUT", body: "AAAA", headers: { "content-length": "4" } })).json()) as { partNumber: number; etag: string };
	const two = (await (await call(`/videos/v1/original.mkv?uploadId=${uploadId}&partNumber=2`, { method: "PUT", body: "BB", headers: { "content-length": "2" } })).json()) as { partNumber: number; etag: string };
	assert.equal(bucket.objects.has("videos/v1/original.mkv"), false);
	assert.equal((await call(`/videos/v1/original.mkv?uploadId=${uploadId}`, { method: "POST", body: JSON.stringify({ parts: [one, two] }) })).status, 200);
	assert.equal(bucket.objects.get("videos/v1/original.mkv")!.bytes.toString(), "AAAABB");
	assert.equal(bucket.objects.get("videos/v1/original.mkv")!.contentType, "video/x-matroska");

	const aborted = (await (await call("/videos/v1/x.mkv?uploads", { method: "POST" })).json()) as { uploadId: string };
	assert.equal(bucket.openUploads(), 1);
	await call(`/videos/v1/x.mkv?uploadId=${aborted.uploadId}`, { method: "DELETE" });
	assert.equal(bucket.openUploads(), 0);
});

test("copies the source into the output prefix inside the bucket", async () => {
	const { call, bucket } = setup();
	const copied = await call("/videos/v1/original.mkv?copyFrom=in%2Fsource.bin", { method: "POST" });
	assert.equal(copied.status, 200);
	assert.equal(bucket.objects.get("videos/v1/original.mkv")!.bytes.toString(), "0123456789");
	assert.equal((await call("/videos/v1/stolen.txt?copyFrom=other%2Fsecret.txt", { method: "POST" })).status, 403);
	assert.equal((await call("/other/x?copyFrom=in%2Fsource.bin", { method: "POST" })).status, 403);
});

test("the job's report reaches the Durable Object", async () => {
	const { call, reports } = setup();
	assert.equal((await call("/__job/finished", { method: "POST", body: JSON.stringify({ ok: false, error: "boom" }) })).status, 200);
	assert.deepEqual(reports, [{ ok: false, error: "boom" }]);
	assert.equal((await call("/__job/finished", { method: "POST", body: "{}" })).status, 400);
	assert.equal((await call("/__job/finished", { method: "GET" })).status, 400, "a GET is a read of a key, and __job is not one");
});
