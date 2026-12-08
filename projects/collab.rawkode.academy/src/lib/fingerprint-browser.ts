import { COLS, DEFAULT_INTERVAL_MS, FRAME_BYTES, ROWS, lumaFromRgba, type Fingerprint } from "./fingerprint.ts";

/** Where to read the video from: a file the browser already holds, or a way to get a fresh signed URL. */
export type VideoSource = Blob | (() => Promise<string>);

/** Videos decoding at once. Seeking is mostly the decoder catching up from a keyframe, so this is close to linear. */
const WORKERS = 4;
/** A signed URL lapses in minutes: renew it this many times per worker before giving up. */
const RENEWALS = 4;

const openVideo = async (source: VideoSource, onUrl?: (url: string) => void) => {
	const video = document.createElement("video");
	video.muted = true;
	video.preload = "auto";
	video.playsInline = true;
	let revoke = () => {};
	let url: string;
	if (source instanceof Blob) {
		url = URL.createObjectURL(source);
		revoke = () => URL.revokeObjectURL(url);
	} else {
		// Reading pixels of a video from another origin needs it fetched with CORS.
		video.crossOrigin = "anonymous";
		url = await source();
	}
	onUrl?.(url);
	await new Promise<void>((resolve, reject) => {
		video.onloadedmetadata = () => resolve();
		video.onerror = () => reject(new Error("The browser can't decode this video"));
		video.src = url;
	});
	return { video, revoke };
};

const seek = (video: HTMLVideoElement, at: number) =>
	new Promise<void>((resolve, reject) => {
		const timer = setTimeout(() => reject(new Error("Seeking the video timed out")), 30_000);
		video.onseeked = () => {
			clearTimeout(timer);
			resolve();
		};
		video.onerror = () => {
			clearTimeout(timer);
			reject(new Error("The video stopped loading"));
		};
		video.currentTime = at;
	});

/**
 * Fingerprints a video in the browser: seek to each second, draw the frame into
 * a COLS x ROWS canvas, keep its brightness. A Blob (the file about to be
 * uploaded) is read in place; a URL provider (a cut already in the drafts
 * bucket) is streamed from there, asked again whenever the signed URL lapses.
 * Returns null when the browser can't decode the video or read its pixels; the
 * cut then simply has no diff.
 */
export const fingerprintVideo = async (
	source: VideoSource,
	onProgress?: (done: number, total: number) => void,
	intervalMs = DEFAULT_INTERVAL_MS,
	signal?: AbortSignal,
): Promise<Fingerprint | null> => {
	const opened: { revoke: () => void }[] = [];
	try {
		const first = await openVideo(source);
		opened.push(first);
		const seconds = first.video.duration;
		if (!Number.isFinite(seconds) || seconds <= 0) return null;
		const count = Math.max(1, Math.floor((seconds * 1000) / intervalMs));
		const luma = new Uint8Array(count * FRAME_BYTES);
		let next = 0;
		let done = 0;

		const work = async (start: { video: HTMLVideoElement; revoke: () => void }) => {
			let { video } = start;
			const canvas = document.createElement("canvas");
			canvas.width = COLS;
			canvas.height = ROWS;
			const context = canvas.getContext("2d", { willReadFrequently: true });
			if (!context) throw new Error("No canvas");
			const frame = new Uint8Array(FRAME_BYTES);
			let renewals = 0;
			for (;;) {
				if (signal?.aborted) throw new Error("Stopped");
				const i = next++;
				if (i >= count) return;
				// Sample mid-interval: the same instant of a cut that was trimmed by whole seconds lines up.
				const at = Math.min((i * intervalMs + intervalMs / 2) / 1000, Math.max(seconds - 0.05, 0));
				for (;;) {
					try {
						await seek(video, at);
						break;
					} catch (cause) {
						if (source instanceof Blob || ++renewals > RENEWALS) throw cause;
						const fresh = await openVideo(source);
						opened.push(fresh);
						video = fresh.video;
					}
				}
				context.drawImage(video, 0, 0, COLS, ROWS);
				lumaFromRgba(context.getImageData(0, 0, COLS, ROWS).data, frame);
				luma.set(frame, i * FRAME_BYTES);
				onProgress?.(++done, count);
			}
		};

		const rest = await Promise.all(Array.from({ length: Math.min(WORKERS, count) - 1 }, () => openVideo(source)));
		opened.push(...rest);
		await Promise.all([first, ...rest].map(work));
		return { intervalMs, count, luma };
	} catch {
		return null;
	} finally {
		for (const o of opened) o.revoke();
	}
};

/** The file an upload is about to send. */
export const fingerprintFile = (file: Blob, onProgress?: (done: number, total: number) => void, intervalMs?: number, signal?: AbortSignal) =>
	fingerprintVideo(file, onProgress, intervalMs, signal);
