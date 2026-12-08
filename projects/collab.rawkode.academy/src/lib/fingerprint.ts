// A cut's fingerprint: one tiny greyscale thumbnail per second of video.
// The staff browser makes it from the file it is about to upload (see
// fingerprint-browser.ts); the portal compares two of them (see diff.ts) to
// find what changed between cuts without anybody rewatching the video.
//
// Layout: a 16 byte header, then `count` frames of COLS x ROWS luma bytes.
//   0   "RKFP"
//   4   version (1)
//   5   columns   6 rows   7 reserved
//   8   interval in ms (u32, little endian)
//   12  frame count (u32, little endian)

export const COLS = 32;
export const ROWS = 18;
export const FRAME_BYTES = COLS * ROWS;
export const HEADER_BYTES = 16;
export const DEFAULT_INTERVAL_MS = 1000;

export interface Fingerprint {
	intervalMs: number;
	count: number;
	/** count * FRAME_BYTES luma values, frame after frame. */
	luma: Uint8Array;
}

export const encodeFingerprint = (fp: Fingerprint): Uint8Array => {
	const out = new Uint8Array(HEADER_BYTES + fp.count * FRAME_BYTES);
	out.set([0x52, 0x4b, 0x46, 0x50, 1, COLS, ROWS, 0]);
	const view = new DataView(out.buffer);
	view.setUint32(8, fp.intervalMs, true);
	view.setUint32(12, fp.count, true);
	out.set(fp.luma.subarray(0, fp.count * FRAME_BYTES), HEADER_BYTES);
	return out;
};

/** Reads a fingerprint, or returns null for anything that isn't one of ours. */
export const decodeFingerprint = (bytes: Uint8Array): Fingerprint | null => {
	if (bytes.length < HEADER_BYTES || String.fromCharCode(...bytes.subarray(0, 4)) !== "RKFP") return null;
	if (bytes[4] !== 1 || bytes[5] !== COLS || bytes[6] !== ROWS) return null;
	const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
	const intervalMs = view.getUint32(8, true);
	const count = view.getUint32(12, true);
	if (intervalMs < 1 || count < 1 || bytes.length !== HEADER_BYTES + count * FRAME_BYTES) return null;
	return { intervalMs, count, luma: bytes.subarray(HEADER_BYTES) };
};

/** Greyscale from RGBA, BT.601. */
export const lumaFromRgba = (rgba: Uint8ClampedArray | Uint8Array, into: Uint8Array) => {
	for (let i = 0, p = 0; i < into.length; i++, p += 4) into[i] = (rgba[p]! * 299 + rgba[p + 1]! * 587 + rgba[p + 2]! * 114) / 1000;
};
