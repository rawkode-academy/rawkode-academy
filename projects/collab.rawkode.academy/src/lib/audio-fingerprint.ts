// A cut's sound, as a fingerprint: for each second of audio, how loud it is in
// BANDS frequency bands (log spaced, 60 Hz to 8 kHz), in dB. Two cuts whose
// pictures match but whose audio was fixed (a hum removed, levels evened out,
// a word re-recorded) differ here, which the picture fingerprint cannot see.
// The fingerprinter container makes it (fingerprinter/extract-audio.ts); the
// portal compares two of them (see diff.ts).
//
// Layout: a 16 byte header, then `count` rows of BANDS bytes.
//   0   "RKAF"
//   4   version (1)
//   5   bands   6-7 reserved
//   8   interval in ms (u32, little endian)
//   12  row count (u32, little endian)

export const BANDS = 16;
export const SAMPLE_RATE = 16000;
export const HEADER_BYTES = 16;
const FRAME = 512;
const FLOOR_DB = -100;

export interface AudioFingerprint {
	intervalMs: number;
	/** Seconds of audio. May be 0 for a cut with no sound. */
	count: number;
	/** count * BANDS bytes: (dB + 100) * 2.55, clamped to 0-255. */
	bands: Uint8Array;
}

export const encodeAudioFingerprint = (fp: AudioFingerprint): Uint8Array => {
	const out = new Uint8Array(HEADER_BYTES + fp.count * BANDS);
	out.set([0x52, 0x4b, 0x41, 0x46, 1, BANDS, 0, 0]);
	const view = new DataView(out.buffer);
	view.setUint32(8, fp.intervalMs, true);
	view.setUint32(12, fp.count, true);
	out.set(fp.bands.subarray(0, fp.count * BANDS), HEADER_BYTES);
	return out;
};

export const decodeAudioFingerprint = (bytes: Uint8Array): AudioFingerprint | null => {
	if (bytes.length < HEADER_BYTES || String.fromCharCode(...bytes.subarray(0, 4)) !== "RKAF") return null;
	if (bytes[4] !== 1 || bytes[5] !== BANDS) return null;
	const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
	const intervalMs = view.getUint32(8, true);
	const count = view.getUint32(12, true);
	if (intervalMs < 1 || bytes.length !== HEADER_BYTES + count * BANDS) return null;
	return { intervalMs, count, bands: bytes.subarray(HEADER_BYTES) };
};

/** FFT bin range (inclusive start, exclusive end) of each band. */
const edges = (() => {
	const bins = FRAME / 2;
	const binHz = SAMPLE_RATE / FRAME;
	const out: [number, number][] = [];
	for (let b = 0; b < BANDS; b++) {
		const low = 60 * (8000 / 60) ** (b / BANDS);
		const high = 60 * (8000 / 60) ** ((b + 1) / BANDS);
		const start = Math.min(Math.max(Math.round(low / binHz), 1), bins - 1);
		out.push([start, Math.min(Math.max(Math.round(high / binHz), start + 1), bins)]);
	}
	return out;
})();

const window = Float64Array.from({ length: FRAME }, (_, i) => 0.5 - 0.5 * Math.cos((2 * Math.PI * i) / FRAME));
const cos = Float64Array.from({ length: FRAME / 2 }, (_, i) => Math.cos((2 * Math.PI * i) / FRAME));
const sin = Float64Array.from({ length: FRAME / 2 }, (_, i) => -Math.sin((2 * Math.PI * i) / FRAME));

/** In-place radix-2 FFT of FRAME points. */
const fft = (re: Float64Array, im: Float64Array) => {
	for (let i = 1, j = 0; i < FRAME; i++) {
		let bit = FRAME >> 1;
		for (; j & bit; bit >>= 1) j ^= bit;
		j ^= bit;
		if (i < j) {
			[re[i], re[j]] = [re[j]!, re[i]!];
			[im[i], im[j]] = [im[j]!, im[i]!];
		}
	}
	for (let size = 2; size <= FRAME; size <<= 1) {
		const half = size >> 1;
		const step = FRAME / size;
		for (let start = 0; start < FRAME; start += size) {
			for (let k = 0; k < half; k++) {
				const a = start + k;
				const b = a + half;
				const wr = cos[k * step]!;
				const wi = sin[k * step]!;
				const tr = re[b]! * wr - im[b]! * wi;
				const ti = re[b]! * wi + im[b]! * wr;
				re[b] = re[a]! - tr;
				im[b] = im[a]! - ti;
				re[a] = re[a]! + tr;
				im[a] = im[a]! + ti;
			}
		}
	}
};

const re = new Float64Array(FRAME);
const im = new Float64Array(FRAME);

/** The band levels of one interval of mono samples in -1..1 (SAMPLE_RATE per second), as BANDS bytes. */
export const bandLevels = (samples: ArrayLike<number>, into: Uint8Array = new Uint8Array(BANDS)): Uint8Array => {
	const power = new Float64Array(BANDS);
	let frames = 0;
	for (let at = 0; at + FRAME <= samples.length; at += FRAME) {
		for (let i = 0; i < FRAME; i++) {
			re[i] = samples[at + i]! * window[i]!;
			im[i] = 0;
		}
		fft(re, im);
		for (let b = 0; b < BANDS; b++) {
			const [from, to] = edges[b]!;
			let sum = 0;
			for (let k = from; k < to; k++) sum += re[k]! * re[k]! + im[k]! * im[k]!;
			power[b]! += sum / (to - from) / (FRAME * FRAME);
		}
		frames++;
	}
	for (let b = 0; b < BANDS; b++) {
		const db = frames === 0 ? FLOOR_DB : 10 * Math.log10(power[b]! / frames + 1e-12);
		into[b] = Math.min(255, Math.max(0, Math.round(((db - FLOOR_DB) / -FLOOR_DB) * 255)));
	}
	return into;
};
