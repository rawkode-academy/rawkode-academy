import { COLS, DEFAULT_INTERVAL_MS, FRAME_BYTES, ROWS, lumaFromRgba, type Fingerprint } from "./fingerprint.ts";

/**
 * Fingerprints a video file in the browser: seek to each second, draw the frame
 * into a COLS x ROWS canvas, keep its brightness. The file is the one the
 * browser is about to upload, so nothing is downloaded and nothing leaves the
 * machine but the (about 0.6 KB per second) result. Returns null when the
 * browser can't decode the file; the cut is still delivered, just without a diff.
 */
export const fingerprintFile = async (
	file: Blob,
	onProgress?: (done: number, total: number) => void,
	intervalMs = DEFAULT_INTERVAL_MS,
	signal?: AbortSignal,
): Promise<Fingerprint | null> => {
	const video = document.createElement("video");
	video.muted = true;
	video.preload = "auto";
	video.playsInline = true;
	const url = URL.createObjectURL(file);
	try {
		await new Promise<void>((resolve, reject) => {
			video.onloadedmetadata = () => resolve();
			video.onerror = () => reject(new Error("The browser can't decode this video"));
			video.src = url;
		});
		const seconds = video.duration;
		if (!Number.isFinite(seconds) || seconds <= 0) return null;
		const count = Math.max(1, Math.floor((seconds * 1000) / intervalMs));
		const canvas = document.createElement("canvas");
		canvas.width = COLS;
		canvas.height = ROWS;
		const context = canvas.getContext("2d", { willReadFrequently: true });
		if (!context) return null;
		const luma = new Uint8Array(count * FRAME_BYTES);
		const frame = new Uint8Array(FRAME_BYTES);
		for (let i = 0; i < count; i++) {
			if (signal?.aborted) return null;
			// Sample mid-interval: the same instant of a cut that was trimmed by whole seconds lines up.
			const at = Math.min((i * intervalMs + intervalMs / 2) / 1000, Math.max(seconds - 0.05, 0));
			await new Promise<void>((resolve, reject) => {
				const timer = setTimeout(() => reject(new Error("Seeking the video timed out")), 20_000);
				video.onseeked = () => {
					clearTimeout(timer);
					resolve();
				};
				video.currentTime = at;
			});
			context.drawImage(video, 0, 0, COLS, ROWS);
			lumaFromRgba(context.getImageData(0, 0, COLS, ROWS).data, frame);
			luma.set(frame, i * FRAME_BYTES);
			onProgress?.(i + 1, count);
		}
		return { intervalMs, count, luma };
	} catch {
		return null;
	} finally {
		URL.revokeObjectURL(url);
	}
};
