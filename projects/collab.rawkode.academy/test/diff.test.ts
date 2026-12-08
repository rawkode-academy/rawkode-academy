import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { diffCuts, mapToLater, type Segment } from "../src/lib/diff.ts";
import { FRAME_BYTES, decodeFingerprint, encodeFingerprint, type Fingerprint } from "../src/lib/fingerprint.ts";

const fixture = (name: string) => decodeFingerprint(new Uint8Array(readFileSync(new URL(`./fixtures/${name}.rkfp`, import.meta.url))))!;
const seconds = (s: Segment) => ({ kind: s.kind, before: s.before.map((x) => x / 1000), after: s.after.map((x) => x / 1000) });

test("fingerprints round-trip and reject anything else", () => {
	const fp: Fingerprint = { intervalMs: 1000, count: 2, luma: Uint8Array.from({ length: 2 * FRAME_BYTES }, (_, i) => i % 251) };
	const back = decodeFingerprint(encodeFingerprint(fp))!;
	assert.equal(back.count, 2);
	assert.deepEqual([...back.luma], [...fp.luma]);
	assert.equal(decodeFingerprint(new Uint8Array(40)), null);
	assert.equal(decodeFingerprint(encodeFingerprint(fp).subarray(0, 100)), null);
});

test("real cuts: trims, a replaced scene, an edited lower third, an insert and a cut tail are found", () => {
	const diff = diffCuts(fixture("orig"), fixture("edit"));
	const kinds = diff.segments.map((s) => s.kind);
	assert.deepEqual(kinds, ["removed", "same", "edited", "replaced", "same", "added", "same", "removed"]);
	const [trimmed, intro, lowerThird, scene, config, inserted, deploy, tail] = diff.segments.map(seconds);
	assert.deepEqual(trimmed, { kind: "removed", before: [0, 3], after: [0, 0] });
	assert.deepEqual(intro, { kind: "same", before: [3, 8], after: [0, 5] });
	// The lower third and logo change the second B shot; one second of slack at the edge.
	assert.equal(lowerThird!.before[0], 8);
	assert.ok(lowerThird!.before[1]! >= 16 && lowerThird!.before[1]! <= 17);
	assert.ok(scene!.before[0]! >= 16 && scene!.before[0]! <= 17 && scene!.before[1] === 24);
	assert.deepEqual(config, { kind: "same", before: [24, 32], after: [21, 29] });
	assert.deepEqual(inserted, { kind: "added", before: [32, 32], after: [29, 35] });
	assert.deepEqual(deploy, { kind: "same", before: [32, 44], after: [35, 47] });
	assert.deepEqual(tail, { kind: "removed", before: [44, 48], after: [47, 47] });
	assert.equal(diff.changed.length, 5);
});

test("a re-encode of the same cut at a lower bitrate has no changes", () => {
	const diff = diffCuts(fixture("orig"), fixture("recode"));
	assert.deepEqual(diff.segments.map(seconds), [{ kind: "same", before: [0, 48], after: [0, 48] }]);
	assert.equal(diff.similarity, 1);
	assert.deepEqual(diff.changed, []);
});

test("mapToLater follows the timeline: shifted, replaced, and cut moments", () => {
	const diff = diffCuts(fixture("orig"), fixture("edit"));
	assert.equal(mapToLater(diff, 1_000), null); // trimmed away
	assert.equal(mapToLater(diff, 5_000), 2_000); // intro moved up 3s
	assert.equal(mapToLater(diff, 26_000), 23_000); // D moved up 3s
	assert.equal(mapToLater(diff, 34_000), 37_000); // E moved down 3s by the insert
	assert.equal(mapToLater(diff, 46_000), null); // the cut tail
});

test("a two hour cut with an inserted intro aligns within the Worker CPU budget", () => {
	const frames = 7200;
	const make = (shift: number): Fingerprint => {
		const luma = new Uint8Array(frames * FRAME_BYTES);
		for (let f = 0; f < frames; f++) {
			// A repeatable, scene-like picture per source second.
			let seed = (f - shift) * 2654435761;
			for (let k = 0; k < FRAME_BYTES; k++) {
				seed = (seed * 1664525 + 1013904223) >>> 0;
				luma[f * FRAME_BYTES + k] = (seed >>> 24) % 256;
			}
		}
		return { intervalMs: 1000, count: frames, luma };
	};
	const started = performance.now();
	const diff = diffCuts(make(0), make(120));
	const elapsed = performance.now() - started;
	assert.ok(elapsed < 20_000, `took ${elapsed}ms`);
	assert.equal(diff.segments[0]!.kind, "added");
	assert.deepEqual(diff.segments[0]!.after, [0, 120_000]);
});
