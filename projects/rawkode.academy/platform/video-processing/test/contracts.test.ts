import assert from "node:assert/strict";
import { test } from "node:test";
import { buildTranscodeStatus, canRead, canWrite, isSafeKey, parseRequest, permissionsFor, resolveSpec, type TranscodeSpec } from "../src/contracts.ts";

test("keys must be simple relative paths", () => {
	assert.ok(isSafeKey("videos/abc123/original.mkv"));
	assert.ok(isSafeKey("studio/recordings/s-1/r-1/program.webm"));
	for (const bad of ["", "/videos/a", "videos//a", "videos/../a", "videos/a/", "videos/.hidden", "videos/a b", "videos/a?x=1", "videos/%2e%2e/a"]) assert.equal(isSafeKey(bad), false, bad);
});

test("parseRequest accepts the two kinds and refuses anything else", () => {
	assert.deepEqual(parseRequest({ kind: "mp3", jobId: "j1", videoId: "v1" }), { kind: "mp3", jobId: "j1", videoId: "v1" });
	assert.equal(parseRequest({ kind: "transcode", jobId: "studio-abc", videoId: "v1", sourceFormat: "webm" }).kind, "transcode");
	assert.throws(() => parseRequest({ kind: "delete", jobId: "j", videoId: "v" }), /kind/);
	assert.throws(() => parseRequest({ kind: "mp3", jobId: "", videoId: "v" }), /jobId/);
	assert.throws(() => parseRequest({ kind: "mp3", jobId: "j", videoId: "../v" }), /videoId/);
	assert.throws(() => parseRequest({ kind: "mp3", jobId: "j", videoId: "v", outputKey: "../../x" }), /outputKey/);
	assert.throws(() => parseRequest({ kind: "transcode", jobId: "j", videoId: "v", outputPrefix: "videos/v" }), /outputPrefix/);
	assert.throws(() => parseRequest({ kind: "transcode", jobId: "j", videoId: "v", sourceFormat: "avi" }), /sourceFormat/);
	assert.throws(() => parseRequest(null), /object/);
});

test("an mp3 job falls back from <id>.mkv to original.mkv", async () => {
	const request = parseRequest({ kind: "mp3", jobId: "j", videoId: "v1" });
	assert.deepEqual(await resolveSpec(request, async (key) => key === "videos/v1/v1.mkv"), { kind: "mp3", jobId: "j", videoId: "v1", sourceKey: "videos/v1/v1.mkv", outputKey: "videos/v1/v1.mp3" });
	assert.deepEqual(await resolveSpec(request, async () => false), { kind: "mp3", jobId: "j", videoId: "v1", sourceKey: "videos/v1/original.mkv", outputKey: "videos/v1/v1.mp3" });
	const explicit = parseRequest({ kind: "mp3", jobId: "j", videoId: "v1", sourceKey: "tmp/a.mkv", outputKey: "tmp/a.mp3" });
	assert.deepEqual(await resolveSpec(explicit, async () => false), { kind: "mp3", jobId: "j", videoId: "v1", sourceKey: "tmp/a.mkv", outputKey: "tmp/a.mp3" });
});

test("a transcode job defaults to videos/<id>/", async () => {
	const spec = await resolveSpec(parseRequest({ kind: "transcode", jobId: "j", videoId: "v1" }), async () => true);
	assert.deepEqual(spec, { kind: "transcode", jobId: "j", videoId: "v1", sourceKey: "videos/v1/original.mkv", sourceFormat: "mkv", outputPrefix: "videos/v1/" });
});

test("a job may read its source and write only where it was told", async () => {
	const transcode = await resolveSpec(parseRequest({ kind: "transcode", jobId: "j", videoId: "v1", sourceKey: "studio/recordings/s/r/program.webm", sourceFormat: "webm" }), async () => true);
	const permissions = permissionsFor(transcode);
	assert.ok(canRead(permissions, "studio/recordings/s/r/program.webm"));
	assert.equal(canRead(permissions, "studio/recordings/s/r/ready.json"), false);
	assert.ok(canRead(permissions, "videos/v1/1080p/0001.ts"), "what it wrote it may read");
	assert.ok(canWrite(permissions, "videos/v1/1080p/0001.ts"));
	assert.equal(canWrite(permissions, "videos/v2/original.mkv"), false);
	assert.equal(canWrite(permissions, "studio/recordings/s/r/program.webm"), false, "the source is read-only");
	assert.equal(canWrite(permissions, "videos/v1/"), false);

	const mp3 = permissionsFor(await resolveSpec(parseRequest({ kind: "mp3", jobId: "j", videoId: "v1" }), async () => false));
	assert.ok(canWrite(mp3, "videos/v1/v1.mp3"));
	assert.equal(canWrite(mp3, "videos/v1/original.mkv"), false);
});

test("the transcode status keeps the fields studio recording ingest attributes an output by", () => {
	const spec: TranscodeSpec = { kind: "transcode", jobId: "j", videoId: "v1", sourceKey: "studio/recordings/s/r/program.webm", sourceFormat: "webm", outputPrefix: "videos/v1/", studio: { studioSessionId: "s", recordingId: "r", sourceBucket: "rawkode-academy-content", sourceEtag: "abc" } };
	const at = new Date("2026-12-08T10:00:00Z");
	assert.deepEqual(buildTranscodeStatus(spec, "running", at), {
		status: "running", videoId: "v1", studioSessionId: "s", recordingId: "r", sourceBucket: "rawkode-academy-content", sourceKey: "studio/recordings/s/r/program.webm", sourceEtag: "abc", sourceFormat: "webm", outputPrefix: "videos/v1/", startedAt: "2026-12-08T10:00:00.000Z",
	});
	assert.equal(buildTranscodeStatus(spec, "complete", at).completedAt, "2026-12-08T10:00:00.000Z");
	const failed = buildTranscodeStatus(spec, "failed", at, "ffmpeg exited 1");
	assert.equal(failed.failedAt, "2026-12-08T10:00:00.000Z");
	assert.equal(failed.error, "ffmpeg exited 1");
	assert.equal(buildTranscodeStatus({ ...spec, studio: undefined }, "running", at).studioSessionId, null);
});
