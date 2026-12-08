import assert from "node:assert/strict";
import { execFileSync, spawn, spawnSync } from "node:child_process";
import { createReadStream, mkdtempSync, statSync } from "node:fs";
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { decodeAudioFingerprint } from "../src/lib/audio-fingerprint.ts";
import { decodeFingerprint } from "../src/lib/fingerprint.ts";

const hasFfmpeg = spawnSync("ffmpeg", ["-version"]).status === 0;

test("the job streams a cut over HTTP, fingerprints its picture and sound and PUTs both", { skip: !hasFfmpeg && "ffmpeg isn't installed" }, async () => {
	const dir = mkdtempSync(join(tmpdir(), "job-"));
	const video = join(dir, "cut.mp4");
	execFileSync("ffmpeg", ["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=s=320x180:r=25:d=7", "-f", "lavfi", "-i", "sine=frequency=440:duration=7", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", video]);

	const puts = new Map<string, { body: Buffer; type: string | undefined }>();
	const server = createServer((request, response) => {
		if (request.method === "PUT") {
			const chunks: Buffer[] = [];
			request.on("data", (c: Buffer) => chunks.push(c));
			request.on("end", () => {
				puts.set(request.url ?? "", { body: Buffer.concat(chunks), type: request.headers["content-type"] });
				response.end();
			});
			return;
		}
		// Like R2: honours Range, which ffmpeg uses to seek.
		const size = statSync(video).size;
		const range = request.headers.range?.match(/bytes=(\d+)-(\d*)/);
		if (range) {
			const start = Number(range[1]);
			const end = range[2] ? Number(range[2]) : size - 1;
			response.writeHead(206, { "content-range": `bytes ${start}-${end}/${size}`, "accept-ranges": "bytes", "content-length": end - start + 1, "content-type": "video/mp4" });
			createReadStream(video, { start, end }).pipe(response);
		} else {
			response.writeHead(200, { "accept-ranges": "bytes", "content-length": size, "content-type": "video/mp4" });
			createReadStream(video).pipe(response);
		}
	}).listen(0, "127.0.0.1");
	await new Promise((resolve) => server.once("listening", resolve));
	const base = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
	try {
		const code = await new Promise<number | null>((resolve) => {
			const child = spawn(process.execPath, ["--experimental-strip-types", "--no-warnings", "fingerprinter/job.ts"], {
				env: { ...process.env, FINGERPRINT_SOURCE_URL: `${base}/cut.mp4`, FINGERPRINT_TARGET_URL: `${base}/cut.fp`, FINGERPRINT_AUDIO_TARGET_URL: `${base}/cut.afp` },
				stdio: "ignore",
			});
			child.on("close", resolve);
		});
		assert.equal(code, 0);
		assert.equal(puts.get("/cut.fp")?.type, "application/octet-stream");
		assert.equal(decodeFingerprint(new Uint8Array(puts.get("/cut.fp")!.body))!.count, 7);
		assert.equal(puts.get("/cut.afp")?.type, "application/octet-stream");
		const sound = decodeAudioFingerprint(new Uint8Array(puts.get("/cut.afp")!.body))!;
		assert.ok(Math.abs(sound.count - 7) <= 1);
	} finally {
		server.close();
	}
});

test("the job refuses a missing or non-http URL", () => {
	const result = spawnSync(process.execPath, ["--experimental-strip-types", "--no-warnings", "fingerprinter/job.ts"], { env: { ...process.env, FINGERPRINT_SOURCE_URL: "file:///etc/passwd", FINGERPRINT_TARGET_URL: "" } });
	assert.notEqual(result.status, 0);
	assert.match(result.stderr.toString(), /must be an http\(s\) URL/);
});
