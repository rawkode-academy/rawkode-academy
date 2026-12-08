import { BANDS, type AudioFingerprint } from "./audio-fingerprint.ts";
import { COLS, FRAME_BYTES, ROWS, type Fingerprint } from "./fingerprint.ts";

// Finds what changed between two cuts of a video from their fingerprints.
//
// Every second of each cut becomes a perceptual hash (which neighbouring
// regions of the picture are brighter, in a 16x9 grid). The two sequences are
// aligned like DNA: a global Needleman-Wunsch alignment, banded so a long cut
// stays cheap, where a matching second scores up, a mismatch scores down, and
// a second present in only one cut costs a gap. Walking the alignment gives
// stretches that are the same, replaced, removed or added, and a map from any
// moment of the old cut to the new one, which is what lets a comment pinned at
// 21:04 in cut 1 open cut 2 where that moment now is.

/** "sound": the picture is the same but the audio is not. */
export type SegmentKind = "same" | "edited" | "replaced" | "removed" | "added" | "changed" | "sound";

export interface Segment {
	kind: SegmentKind;
	/** Milliseconds in the earlier cut. Empty (start = end) for an addition. */
	before: [number, number];
	/** Milliseconds in the later cut. Empty for a removal. */
	after: [number, number];
}

export interface CutDiff {
	segments: Segment[];
	/** Seconds that match in both cuts, as a share of the longer cut. */
	similarity: number;
	/** Everything but the unchanged stretches, in order. */
	changed: Segment[];
}

const HASH_COLS = 16;
const HASH_ROWS = 9;
const HASH_BITS = (HASH_COLS - 1) * HASH_ROWS * 2;
const WORDS = Math.ceil(HASH_BITS / 32);

/** Two seconds are the same only when no more than this many of the hash's 270 bits differ... */
const MATCH_BITS = 30;
/** ...and their 16x9 pictures are, on average, this close (0-255). Flat frames hash alike; this tells them apart. */
const MATCH_LUMA = 12;
/** Fine check on a matched second: cells of the 32x18 picture that moved by this much... */
const CELL_DELTA = 40;
/** ...and how many such cells make the second "edited" (an overlay, a typo, a new logo). */
const CELL_COUNT = 3;
/** Same-looking seconds sandwiched between changes, up to this many, are folded into them. */
const BRIDGE = 1;
/** Changes with no more than this much unchanged video between them are shown as one change. */
const MERGE_GAP_STEPS = 3;

const MATCH = 4;
const MISMATCH = -4;
const GAP = -3;

const popcount = (value: number) => {
	value -= (value >>> 1) & 0x55555555;
	value = (value & 0x33333333) + ((value >>> 2) & 0x33333333);
	return (((value + (value >>> 4)) & 0x0f0f0f0f) * 0x01010101) >>> 24;
};

const POOLED = HASH_COLS * HASH_ROWS;

/** Average 2x2 blocks: 32x18 -> 16x9. */
const pool = (luma: Uint8Array, offset: number, into: Float32Array) => {
	for (let y = 0; y < HASH_ROWS; y++) {
		for (let x = 0; x < HASH_COLS; x++) {
			const i = offset + y * 2 * COLS + x * 2;
			into[y * HASH_COLS + x] = (luma[i]! + luma[i + 1]! + luma[i + COLS]! + luma[i + COLS + 1]!) / 4;
		}
	}
};

/** Every second as its 16x9 picture, for the fine comparison. */
const pooledFrames = (fp: Fingerprint): Uint8Array => {
	const out = new Uint8Array(fp.count * POOLED);
	const grid = new Float32Array(POOLED);
	for (let f = 0; f < fp.count; f++) {
		pool(fp.luma, f * FRAME_BYTES, grid);
		for (let k = 0; k < POOLED; k++) out[f * POOLED + k] = grid[k]!;
	}
	return out;
};

const closeEnough = (a: Uint8Array, i: number, b: Uint8Array, j: number) => {
	let sum = 0;
	for (let k = 0; k < POOLED; k++) sum += Math.abs(a[i * POOLED + k]! - b[j * POOLED + k]!);
	return sum <= MATCH_LUMA * POOLED;
};

/**
 * Two bits per neighbouring pair: "left is brighter" and "right is brighter",
 * each only past a small dead zone, so flat areas and codec noise set nothing.
 */
const hashes = (fp: Fingerprint): Uint32Array => {
	const out = new Uint32Array(fp.count * WORDS);
	const grid = new Float32Array(HASH_COLS * HASH_ROWS);
	for (let f = 0; f < fp.count; f++) {
		pool(fp.luma, f * FRAME_BYTES, grid);
		let bit = 0;
		for (let y = 0; y < HASH_ROWS; y++) {
			for (let x = 0; x < HASH_COLS - 1; x++) {
				const left = grid[y * HASH_COLS + x]!;
				const right = grid[y * HASH_COLS + x + 1]!;
				if (left > right + 4) out[f * WORDS + (bit >> 5)]! |= 1 << (bit & 31);
				bit++;
				if (right > left + 4) out[f * WORDS + (bit >> 5)]! |= 1 << (bit & 31);
				bit++;
			}
		}
	}
	return out;
};

const hamming = (a: Uint32Array, i: number, b: Uint32Array, j: number) => {
	let bits = 0;
	for (let w = 0; w < WORDS; w++) bits += popcount(a[i * WORDS + w]! ^ b[j * WORDS + w]!);
	return bits;
};

const OP_MATCH = 0;
const OP_MISMATCH = 1;
const OP_REMOVED = 2; // only in the earlier cut
const OP_ADDED = 3; // only in the later cut

/** Global alignment of two hash sequences, restricted to a band around the diagonal. */
const align = (a: Uint32Array, pa: Uint8Array, n: number, b: Uint32Array, pb: Uint8Array, m: number) => {
	const band = Math.max(120, Math.min(Math.max(n, m), 900));
	const width = 2 * band + 1;
	const centre = (i: number) => Math.round((i * m) / n);
	const trace = new Uint8Array((n + 1) * width);
	const NEG = -1e9;
	let previous = new Float64Array(width).fill(NEG);
	let current = new Float64Array(width).fill(NEG);
	const slot = (i: number, j: number) => j - centre(i) + band;

	for (let i = 0; i <= n; i++) {
		current.fill(NEG);
		const lo = Math.max(0, centre(i) - band);
		const hi = Math.min(m, centre(i) + band);
		for (let j = lo; j <= hi; j++) {
			const s = slot(i, j);
			if (i === 0 && j === 0) {
				current[s] = 0;
				continue;
			}
			let best = NEG;
			let op = OP_MATCH;
			if (i > 0 && j > 0) {
				const ps = j - 1 - centre(i - 1) + band;
				if (ps >= 0 && ps < width && previous[ps]! > NEG) {
					const isMatch = hamming(a, i - 1, b, j - 1) <= MATCH_BITS && closeEnough(pa, i - 1, pb, j - 1);
					const score = previous[ps]! + (isMatch ? MATCH : MISMATCH);
					if (score > best) {
						best = score;
						op = isMatch ? OP_MATCH : OP_MISMATCH;
					}
				}
			}
			if (i > 0) {
				const ps = j - centre(i - 1) + band;
				if (ps >= 0 && ps < width && previous[ps]! > NEG && previous[ps]! + GAP > best) {
					best = previous[ps]! + GAP;
					op = OP_REMOVED;
				}
			}
			if (j > 0) {
				const cs = s - 1;
				if (cs >= 0 && current[cs]! > NEG && current[cs]! + GAP > best) {
					best = current[cs]! + GAP;
					op = OP_ADDED;
				}
			}
			current[s] = best;
			trace[i * width + s] = op;
		}
		[previous, current] = [current, previous];
	}

	const ops: number[] = [];
	let i = n;
	let j = m;
	while (i > 0 || j > 0) {
		const op = trace[i * width + slot(i, j)]!;
		ops.push(op);
		if (op === OP_MATCH || op === OP_MISMATCH) {
			i--;
			j--;
		} else if (op === OP_REMOVED) i--;
		else j--;
	}
	return ops.reverse();
};

/** Compares one second of each by the fine 32x18 picture. */
const looksEdited = (a: Fingerprint, i: number, b: Fingerprint, j: number) => {
	let cells = 0;
	for (let k = 0; k < FRAME_BYTES; k++) {
		if (Math.abs(a.luma[i * FRAME_BYTES + k]! - b.luma[j * FRAME_BYTES + k]!) > CELL_DELTA && ++cells >= CELL_COUNT) return true;
	}
	return false;
};

export const diffCuts = (earlier: Fingerprint, later: Fingerprint): CutDiff => {
	const n = earlier.count;
	const m = later.count;
	const ops = align(hashes(earlier), pooledFrames(earlier), n, hashes(later), pooledFrames(later), m);

	// One label per aligned step, with where each side stands.
	interface Step {
		kind: SegmentKind;
		i: number;
		j: number;
	}
	const steps: Step[] = [];
	let i = 0;
	let j = 0;
	let matched = 0;
	for (const op of ops) {
		if (op === OP_MATCH) {
			const edited = looksEdited(earlier, i, later, j);
			if (!edited) matched++;
			steps.push({ kind: edited ? "edited" : "same", i, j });
			i++;
			j++;
		} else if (op === OP_MISMATCH) {
			steps.push({ kind: "replaced", i, j });
			i++;
			j++;
		} else if (op === OP_REMOVED) {
			steps.push({ kind: "removed", i, j });
			i++;
		} else {
			steps.push({ kind: "added", i, j });
			j++;
		}
	}

	// A few "same" seconds between two changes are more likely a coincidence than real.
	const isChange = (kind: SegmentKind) => kind === "removed" || kind === "added" || kind === "replaced";
	for (let s = 1; s < steps.length; ) {
		if (steps[s]!.kind !== "same") {
			s++;
			continue;
		}
		let end = s;
		while (end < steps.length && steps[end]!.kind === "same") end++;
		const left = steps[s - 1]!.kind;
		const right = steps[end]?.kind;
		if (right !== undefined && end - s <= BRIDGE && left !== "same") {
			if (isChange(left) && isChange(right)) for (let k = s; k < end; k++) steps[k]!.kind = "replaced";
			else if (left === "edited" && right === "edited") for (let k = s; k < end; k++) steps[k]!.kind = "edited";
		}
		s = end;
	}

	// A lone "edited" second against a change is the change's edge, not a separate edit.
	for (let s = 0; s < steps.length; s++) {
		if (steps[s]!.kind !== "edited") continue;
		let end = s;
		while (end < steps.length && steps[end]!.kind === "edited") end++;
		const next = steps[end]?.kind;
		const before = steps[s - 1]?.kind;
		if (end - s <= BRIDGE && ((next !== undefined && isChange(next)) || (before !== undefined && isChange(before)))) {
			for (let k = s; k < end; k++) steps[k]!.kind = "replaced";
		}
		s = end - 1;
	}

	// Runs of removed/added/replaced steps become one block.
	const segments: Segment[] = [];
	const ms = (fp: Fingerprint, index: number) => Math.min(index * fp.intervalMs, 24 * 3600 * 1000);
	for (let s = 0; s < steps.length; ) {
		const first = steps[s]!;
		let end = s + 1;
		const group = (kind: SegmentKind) => (kind === "same" ? "same" : kind === "edited" ? "edited" : "change");
		while (end < steps.length && group(steps[end]!.kind) === group(first.kind)) end++;
		const last = steps[end - 1]!;
		const beforeEnd = last.kind === "added" ? last.i : last.i + 1;
		const afterEnd = last.kind === "removed" ? last.j : last.j + 1;
		let kind = first.kind;
		if (isChange(first.kind)) {
			const run = steps.slice(s, end);
			const hasBefore = run.some((x) => x.kind !== "added");
			const hasAfter = run.some((x) => x.kind !== "removed");
			kind = hasBefore && hasAfter ? "replaced" : hasBefore ? "removed" : "added";
		}
		segments.push({
			kind,
			before: [ms(earlier, first.i), ms(earlier, kind === "added" ? first.i : beforeEnd)],
			after: [ms(later, first.j), ms(later, kind === "removed" ? first.j : afterEnd)],
		});
		s = end;
	}

	// A real screen recording flickers: changes a few seconds apart are one edit to a viewer.
	const merged: Segment[] = [];
	for (let k = 0; k < segments.length; k++) {
		const segment = segments[k]!;
		const last = merged.at(-1);
		const gap = merged.at(-2);
		if (segment.kind !== "same" && last?.kind === "same" && gap && gap.kind !== "same" && last.before[1] - last.before[0] <= MERGE_GAP_STEPS * earlier.intervalMs) {
			merged.pop();
			const first = merged.pop()!;
			const before: [number, number] = [first.before[0], segment.before[1]];
			const after: [number, number] = [first.after[0], segment.after[1]];
			const kind: SegmentKind =
				before[0] === before[1] ? "added" : after[0] === after[1] ? "removed" : first.kind === segment.kind && first.kind !== "replaced" ? first.kind : first.kind === "edited" && segment.kind === "edited" ? "edited" : "changed";
			merged.push({ kind, before, after });
		} else merged.push(segment);
	}

	return {
		segments: merged,
		similarity: Math.max(n, m) === 0 ? 1 : matched / Math.max(n, m),
		changed: merged.filter((x) => x.kind !== "same"),
	};
};

/** Where a moment of the earlier cut is in the later one, or null if it was cut. */
export const mapToLater = (diff: CutDiff, beforeMs: number): number | null => {
	for (const segment of diff.segments) {
		const [from, to] = segment.before;
		if (beforeMs < from || beforeMs >= to) continue;
		if (segment.kind === "removed") return null;
		const [afterFrom, afterTo] = segment.after;
		if (segment.kind === "replaced") return afterFrom;
		return Math.min(afterFrom + (beforeMs - from), Math.max(afterTo - 1, afterFrom));
	}
	return null;
};

/** A second's sound differs when its band levels are, on average, this many dB apart (a level or tone change)... */
const SOUND_MEAN_DB = 5;
/** ...or when any one band is this far apart (a hum removed, a click or a beep added). A 64 kbps re-encode of real speech peaks near 4 dB mean and 6 dB in one band, so it stays under both. */
const SOUND_BAND_DB = 24;
/** Sound changes with no more than this many matching seconds between them are one change. */
const SOUND_MERGE_S = 2;

const soundDiffers = (a: AudioFingerprint, i: number, b: AudioFingerprint, j: number) => {
	let sum = 0;
	let widest = 0;
	for (let k = 0; k < BANDS; k++) {
		const gap = Math.abs(a.bands[i * BANDS + k]! - b.bands[j * BANDS + k]!);
		sum += gap;
		widest = Math.max(widest, gap);
	}
	return (sum / BANDS) * (100 / 255) > SOUND_MEAN_DB || widest * (100 / 255) > SOUND_BAND_DB;
};

/**
 * Adds the stretches where the picture is unchanged but the sound is. The video
 * alignment says which second of one cut is which second of the other, so the
 * audio of aligned seconds is compared. Nothing is added when either cut has no
 * audio fingerprint, or no sound at all.
 */
export const withSoundChanges = (diff: CutDiff, earlier: AudioFingerprint | null, later: AudioFingerprint | null): CutDiff => {
	if (!earlier || !later || earlier.count === 0 || later.count === 0) return diff;
	const segments: Segment[] = [];
	for (const segment of diff.segments) {
		if (segment.kind !== "same") {
			segments.push(segment);
			continue;
		}
		const step = earlier.intervalMs;
		const first = Math.round(segment.before[0] / step);
		const firstAfter = Math.round(segment.after[0] / later.intervalMs);
		const seconds = Math.round((segment.before[1] - segment.before[0]) / step);
		const differs: boolean[] = [];
		for (let k = 0; k < seconds; k++) {
			const i = first + k;
			const j = firstAfter + k;
			differs.push(i < earlier.count && j < later.count && soundDiffers(earlier, i, later, j));
		}
		// Runs of differing seconds, folding together runs a couple of seconds apart.
		const runs: [number, number][] = [];
		for (let k = 0; k < seconds; ) {
			if (!differs[k]) {
				k++;
				continue;
			}
			let end = k;
			while (end < seconds && differs[end]) end++;
			const last = runs.at(-1);
			if (last && k - last[1] <= SOUND_MERGE_S) last[1] = end;
			else runs.push([k, end]);
			k = end;
		}
		if (runs.length === 0) {
			segments.push(segment);
			continue;
		}
		let at = 0;
		const piece = (kind: SegmentKind, from: number, to: number) =>
			segments.push({ kind, before: [segment.before[0] + from * step, segment.before[0] + to * step], after: [segment.after[0] + from * later.intervalMs, segment.after[0] + to * later.intervalMs] });
		for (const [from, to] of runs) {
			if (from > at) piece("same", at, from);
			piece("sound", from, to);
			at = to;
		}
		if (at < seconds) piece("same", at, seconds);
	}
	return { ...diff, segments, changed: segments.filter((x) => x.kind !== "same") };
};
