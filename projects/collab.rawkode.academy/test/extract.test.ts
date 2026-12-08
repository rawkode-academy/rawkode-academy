import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { extractFingerprint } from "../fingerprinter/extract.ts";
import { FRAME_BYTES } from "../src/lib/fingerprint.ts";

const hasFfmpeg = spawnSync("ffmpeg", ["-version"]).status === 0;

test("ffmpeg fingerprints one frame per second, taken mid-second, in full-range luma", { skip: !hasFfmpeg && "ffmpeg isn't installed" }, async () => {
	const file = join(mkdtempSync(join(tmpdir(), "fp-")), "scenes.mp4");
	// 3s black, 3s mid-grey, 3s white; a cut at each whole second would be ambiguous, so the scenes sit on them.
	const scene = (colour: string) => ["-f", "lavfi", "-i", `color=c=${colour}:s=320x180:r=25:d=3`];
	execFileSync("ffmpeg", ["-v", "error", "-y", ...scene("black"), ...scene("0x808080"), ...scene("white"), "-filter_complex", "[0][1][2]concat=n=3:v=1:a=0,format=yuv420p", "-c:v", "libx264", "-g", "50", file]);
	const fp = await extractFingerprint(file);
	assert.equal(fp.count, 9);
	const mean = (frame: number) => fp.luma.subarray(frame * FRAME_BYTES, (frame + 1) * FRAME_BYTES).reduce((a, b) => a + b, 0) / FRAME_BYTES;
	for (const frame of [0, 1, 2]) assert.ok(mean(frame) < 10, `second ${frame} should be black, is ${mean(frame)}`);
	for (const frame of [3, 4, 5]) assert.ok(Math.abs(mean(frame) - 128) < 12, `second ${frame} should be grey, is ${mean(frame)}`);
	for (const frame of [6, 7, 8]) assert.ok(mean(frame) > 245, `second ${frame} should be white, is ${mean(frame)}`);
});
