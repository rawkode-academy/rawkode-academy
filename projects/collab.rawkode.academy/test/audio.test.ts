import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { extractAudioFingerprint } from "../fingerprinter/extract-audio.ts";
import { BANDS, SAMPLE_RATE, bandLevels, decodeAudioFingerprint, encodeAudioFingerprint } from "../src/lib/audio-fingerprint.ts";
import { diffCuts, withSoundChanges } from "../src/lib/diff.ts";
import { DEFAULT_INTERVAL_MS, FRAME_BYTES, type Fingerprint } from "../src/lib/fingerprint.ts";

const hasFfmpeg = spawnSync("ffmpeg", ["-version"]).status === 0;

const tone = (hz: number, amplitude = 0.5) => Float32Array.from({ length: SAMPLE_RATE }, (_, i) => amplitude * Math.sin((2 * Math.PI * hz * i) / SAMPLE_RATE));

test("band levels follow the pitch and the loudness of a second of sound", () => {
	const low = bandLevels(tone(200));
	const high = bandLevels(tone(4000));
	assert.equal(low.length, BANDS);
	assert.ok(low.indexOf(Math.max(...low)) < high.indexOf(Math.max(...high)));
	const quiet = bandLevels(tone(200, 0.05));
	assert.ok(Math.max(...quiet) < Math.max(...low) - 20, "ten times quieter is about 20 dB down");
	assert.deepEqual([...bandLevels(new Float32Array(SAMPLE_RATE))], new Array(BANDS).fill(0)); // silence
});

test("an audio fingerprint round-trips and rejects anything else", () => {
	const fp = { intervalMs: 1000, count: 2, bands: Uint8Array.from({ length: 2 * BANDS }, (_, i) => i) };
	const decoded = decodeAudioFingerprint(encodeAudioFingerprint(fp))!;
	assert.equal(decoded.count, 2);
	assert.deepEqual([...decoded.bands], [...fp.bands]);
	assert.equal(decodeAudioFingerprint(new Uint8Array(20)), null);
	assert.equal(decodeAudioFingerprint(encodeAudioFingerprint(fp).subarray(0, 30)), null);
});

/** The same picture throughout, so only the sound can differ. */
const picture = (seconds: number): Fingerprint => ({ intervalMs: DEFAULT_INTERVAL_MS, count: seconds, luma: Uint8Array.from({ length: seconds * FRAME_BYTES }, (_, i) => (i * 7) % 251) });

test("sound-only fixes are found; a re-encode is not a change", { skip: !hasFfmpeg && "ffmpeg isn't installed" }, async () => {
	const dir = mkdtempSync(join(tmpdir(), "audio-"));
	// Speech-ish: a 440 Hz voice, wobbling, over a constant 120 Hz hum. The fix drops the hum and adds a 1 kHz chime from 5 s to 8 s.
	const voice = "0.3*sin(2*PI*440*t)*(0.6+0.4*sin(2*PI*2*t))";
	const original = `${voice}+0.12*sin(2*PI*120*t)`;
	const fixed = `${voice}+between(t,5,8)*0.2*sin(2*PI*1000*t)`;
	const make = (name: string, expression: string, bitrate: string) => {
		const file = join(dir, name);
		execFileSync("ffmpeg", ["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=s=160x90:r=10:d=12", "-f", "lavfi", "-i", `aevalsrc='${expression}':s=48000:d=12`, "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", "-b:a", bitrate, "-shortest", file]);
		return file;
	};
	const [a, b, c] = await Promise.all([extractAudioFingerprint(make("v1.mp4", original, "128k")), extractAudioFingerprint(make("v2.mp4", fixed, "128k")), extractAudioFingerprint(make("v3.mp4", original, "48k"))]);
	assert.ok(Math.abs(a.count - 12) <= 1);

	const picturesMatch = diffCuts(picture(12), picture(12));
	const found = withSoundChanges(picturesMatch, a, b);
	const sound = found.segments.filter((s) => s.kind === "sound");
	assert.equal(sound.length, 1, JSON.stringify(found.segments));
	// The hum is gone for the whole clip, so the change spans it; at least the chime stretch is inside it.
	assert.ok(sound[0]!.before[0] <= 5000 && sound[0]!.before[1] >= 8000);

	// A beep and nothing else: one narrow band moves.
	const beeped = withSoundChanges(picturesMatch, a, await extractAudioFingerprint(make("v4.mp4", `${original}+between(t,6,7)*0.3*sin(2*PI*3000*t)`, "128k")));
	assert.deepEqual(beeped.segments.filter((s) => s.kind === "sound").map((s) => s.before), [[6000, 7000]]);

	const recoded = withSoundChanges(picturesMatch, a, c);
	assert.deepEqual(recoded.segments.map((s) => s.kind), ["same"], "a lower bitrate of the same sound is not a change");
});

test("a cut with no sound, or an unreadable one, adds nothing", () => {
	const diff = diffCuts(picture(5), picture(5));
	assert.equal(withSoundChanges(diff, null, null), diff);
	assert.equal(withSoundChanges(diff, { intervalMs: 1000, count: 0, bands: new Uint8Array(0) }, { intervalMs: 1000, count: 5, bands: new Uint8Array(5 * BANDS) }), diff);
});
