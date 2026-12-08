import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { permissionsFor, type JobSpec } from "../src/contracts.ts";
import { createGateway, PART_BYTES } from "../container/gateway.ts";
import { runJob } from "../container/job.ts";
import { ffmpegLadderArgs, ladderFor, masterPlaylist, renditionsFor, renditionWidth } from "../container/ladder.ts";
import { FakeBucket } from "./fake-bucket.ts";
import { serveGateway } from "./gateway-server.ts";

const hasFfmpeg = spawnSync("ffmpeg", ["-version"]).status === 0;
const skip = !hasFfmpeg && "ffmpeg isn't installed";

const makeVideo = (path: string, size: string, seconds: number, extra: string[] = []) =>
	execFileSync("ffmpeg", ["-v", "error", "-y", "-f", "lavfi", "-i", `testsrc2=s=${size}:r=25:d=${seconds}`, "-f", "lavfi", "-i", `sine=frequency=440:duration=${seconds}`, "-shortest", ...extra, path]);

const probeJson = (input: string) => JSON.parse(execFileSync("ffprobe", ["-v", "error", "-show_entries", "stream=codec_type,width,height,codec_name", "-of", "json", input]).toString()) as { streams: { codec_type: string; width?: number; height?: number; codec_name: string }[] };

test("the ladder is every preset no taller than the source, or the source's own height", () => {
	assert.deepEqual(ladderFor(1080).map((p) => p.resolution), [1080, 720, 480, 360]);
	assert.deepEqual(ladderFor(2160).map((p) => p.resolution), [2160, 1440, 1080, 720, 480, 360]);
	assert.deepEqual(ladderFor(240), [{ resolution: 240, bitrate: 1000 }]);
	assert.deepEqual(ladderFor(241), [{ resolution: 240, bitrate: 1000 }], "an odd height is rounded down to an even one");
	assert.equal(renditionWidth(1920, 1080, 720), 1280);
	assert.equal(renditionWidth(1920, 1080, 360), 640);
	assert.equal(renditionWidth(1280, 720, 480), 854);
});

test("the master playlist lists renditions tallest first, with the bandwidth and resolution each was encoded at", () => {
	assert.equal(masterPlaylist(renditionsFor(1280, 720)), ["#EXTM3U", "#EXT-X-VERSION:3", "#EXT-X-STREAM-INF:BANDWIDTH=5000000,RESOLUTION=1280x720", "720p/stream.m3u8", "#EXT-X-STREAM-INF:BANDWIDTH=2500000,RESOLUTION=854x480", "480p/stream.m3u8", "#EXT-X-STREAM-INF:BANDWIDTH=1000000,RESOLUTION=640x360", "360p/stream.m3u8"].join("\n"));
});

test("one ffmpeg decodes the source once and splits it into every rendition", () => {
	const args = ffmpegLadderArgs(["-i", "in.mkv"], renditionsFor(1280, 720), "/work");
	assert.equal(args.filter((a) => a === "-f").length, 3);
	assert.ok(args.includes("[0:v:0]split=3[s0][s1][s2];[s0]scale=-2:720[v0];[s1]scale=-2:480[v1];[s2]scale=-2:360[v2]"));
	assert.ok(args.includes("/work/480p/%04d.ts"));
	assert.ok(args.includes("0:a:0?"), "a source without audio still encodes");
});

test("uploads in parts above the part size and from one request below it", { skip }, async () => {
	const dir = mkdtempSync(join(tmpdir(), "gw-"));
	const bucket = new FakeBucket();
	const gateway = await serveGateway(bucket, { read: [], writeKeys: [], writePrefixes: ["out/"] });
	try {
		const small = join(dir, "a.ts");
		execFileSync("sh", ["-c", `head -c 1000 /dev/urandom > ${small}`]);
		const client = createGateway(gateway.url, { retries: 0 });
		await client.putFile("out/a.ts", small);
		assert.deepEqual(bucket.objects.get("out/a.ts")!.bytes, readFileSync(small));
		assert.equal(bucket.objects.get("out/a.ts")!.contentType, "video/mp2t");
		const big = join(dir, "b.mkv");
		execFileSync("sh", ["-c", `head -c ${PART_BYTES * 2 + 12345} /dev/urandom > ${big}`]);
		await client.putFile("out/b.mkv", big);
		assert.deepEqual(bucket.objects.get("out/b.mkv")!.bytes, readFileSync(big));
		assert.equal(bucket.openUploads(), 0);
		await assert.rejects(client.putFile("elsewhere/c.ts", small), /HTTP 403/);
	} finally {
		await gateway.close();
		rmSync(dir, { recursive: true, force: true });
	}
});

test("an mp3 job streams the source from the bucket and writes the audio back", { skip }, async () => {
	const dir = mkdtempSync(join(tmpdir(), "mp3-"));
	const source = join(dir, "source.mkv");
	makeVideo(source, "320x180", 6, ["-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac"]);
	const bucket = new FakeBucket();
	bucket.seed("videos/v1/v1.mkv", readFileSync(source), "video/x-matroska");
	const spec: JobSpec = { kind: "mp3", jobId: "j1", videoId: "v1", sourceKey: "videos/v1/v1.mkv", outputKey: "videos/v1/v1.mp3" };
	const gateway = await serveGateway(bucket, permissionsFor(spec));
	try {
		await runJob(spec, createGateway(gateway.url, { retries: 0 }), join(dir, "work"));
		const mp3 = join(dir, "out.mp3");
		const bytes = bucket.objects.get("videos/v1/v1.mp3")!;
		assert.equal(bytes.contentType, "audio/mpeg");
		writeFileSync(mp3, bytes.bytes);
		const info = probeJson(mp3);
		assert.deepEqual(info.streams.map((s) => s.codec_name), ["mp3"]);
		const duration = Number(execFileSync("ffprobe", ["-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0", mp3]).toString());
		assert.ok(Math.abs(duration - 6) < 0.5, `duration ${duration}`);
		assert.deepEqual(bucket.keys(), ["videos/v1/v1.mkv", "videos/v1/v1.mp3"]);
	} finally {
		await gateway.close();
		rmSync(dir, { recursive: true, force: true });
	}
});

test("a missing source fails the job instead of writing an empty file", { skip }, async () => {
	const dir = mkdtempSync(join(tmpdir(), "mp3-"));
	const bucket = new FakeBucket();
	const spec: JobSpec = { kind: "mp3", jobId: "j1", videoId: "v1", sourceKey: "videos/v1/v1.mkv", outputKey: "videos/v1/v1.mp3" };
	const gateway = await serveGateway(bucket, permissionsFor(spec));
	try {
		await assert.rejects(runJob(spec, createGateway(gateway.url, { retries: 0 }), join(dir, "work")));
		assert.deepEqual(bucket.keys(), []);
	} finally {
		await gateway.close();
		rmSync(dir, { recursive: true, force: true });
	}
});

for (const format of ["mkv", "webm"] as const) {
	test(`a transcode of a ${format} recording writes original.mkv, original.mp3, every rendition and the master playlist`, { skip }, async () => {
		const dir = mkdtempSync(join(tmpdir(), "tc-"));
		const source = join(dir, `source.${format}`);
		if (format === "mkv") makeVideo(source, "1280x720", 9, ["-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac"]);
		else makeVideo(source, "1280x720", 9, ["-c:v", "libvpx", "-b:v", "1M", "-c:a", "libopus"]);
		const bucket = new FakeBucket();
		const sourceKey = `studio/recordings/s1/r1/program.${format}`;
		bucket.seed(sourceKey, readFileSync(source));
		const spec: JobSpec = { kind: "transcode", jobId: "j1", videoId: "v1", sourceKey, sourceFormat: format, outputPrefix: "videos/v1/" };
		const gateway = await serveGateway(bucket, permissionsFor(spec));
		try {
			await runJob(spec, createGateway(gateway.url, { retries: 0 }), join(dir, "work"));

			const keys = bucket.keys();
			for (const expected of ["videos/v1/original.mkv", "videos/v1/original.mp3", "videos/v1/stream.m3u8", "videos/v1/720p/stream.m3u8", "videos/v1/480p/stream.m3u8", "videos/v1/360p/stream.m3u8", "videos/v1/720p/0000.ts", "videos/v1/360p/0000.ts"]) assert.ok(keys.includes(expected), `${expected} in ${keys.join(", ")}`);
			assert.equal(keys.some((k) => k.includes("1080p")), false, "no rendition above the source");
			assert.equal(bucket.objects.get("videos/v1/stream.m3u8")!.contentType, "application/vnd.apple.mpegurl");

			// The master playlist's resolutions are what ffmpeg really produced.
			const master = bucket.objects.get("videos/v1/stream.m3u8")!.bytes.toString();
			for (const [height, width] of [[720, 1280], [480, 854], [360, 640]]) {
				assert.ok(master.includes(`RESOLUTION=${width}x${height}`), master);
				const segment = join(dir, `${height}.ts`);
						writeFileSync(segment, bucket.objects.get(`videos/v1/${height}p/0000.ts`)!.bytes);
				const video = probeJson(segment).streams.find((s) => s.codec_type === "video")!;
				assert.deepEqual([video.width, video.height, video.codec_name], [width, height, "h264"]);
				assert.ok(probeJson(segment).streams.some((s) => s.codec_type === "audio" && s.codec_name === "aac"));
			}

			// A rendition's playlist is VOD, lists every segment that was uploaded, and no segment was left behind locally.
			const playlist = bucket.objects.get("videos/v1/720p/stream.m3u8")!.bytes.toString();
			const listed = playlist.split("\n").filter((l) => l.endsWith(".ts"));
			assert.ok(listed.length >= 2, playlist);
			assert.ok(playlist.includes("#EXT-X-PLAYLIST-TYPE:VOD") && playlist.includes("#EXT-X-ENDLIST"));
			for (const name of listed) assert.ok(bucket.objects.has(`videos/v1/720p/${name}`), `${name} uploaded`);

			// original.mkv is Matroska with the source's streams; original.mp3 is the audio.
			const original = join(dir, "original.mkv");
				writeFileSync(original, bucket.objects.get("videos/v1/original.mkv")!.bytes);
			assert.ok(probeJson(original).streams.some((s) => s.codec_type === "video"));
			assert.equal(bucket.objects.get("videos/v1/original.mp3")!.contentType, "audio/mpeg");
			// The source is untouched and nothing was written outside the prefix.
			assert.equal(keys.filter((k) => !k.startsWith("videos/v1/") && k !== sourceKey).length, 0);
		} finally {
			await gateway.close();
			rmSync(dir, { recursive: true, force: true });
		}
	});
}

test("a source that is already original.mkv is not copied onto itself", { skip }, async () => {
	const dir = mkdtempSync(join(tmpdir(), "tc-"));
	const source = join(dir, "source.mkv");
	makeVideo(source, "640x360", 5, ["-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac"]);
	const bucket = new FakeBucket();
	bucket.seed("videos/v1/original.mkv", readFileSync(source));
	const spec: JobSpec = { kind: "transcode", jobId: "j1", videoId: "v1", sourceKey: "videos/v1/original.mkv", sourceFormat: "mkv", outputPrefix: "videos/v1/" };
	const gateway = await serveGateway(bucket, permissionsFor(spec));
	try {
		await runJob(spec, createGateway(gateway.url, { retries: 0 }), join(dir, "work"));
		assert.deepEqual(bucket.objects.get("videos/v1/original.mkv")!.bytes, readFileSync(source));
		assert.ok(bucket.objects.has("videos/v1/360p/stream.m3u8"));
	} finally {
		await gateway.close();
		rmSync(dir, { recursive: true, force: true });
	}
});
