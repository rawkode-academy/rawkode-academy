import { spawn } from "node:child_process";
import { COLS, DEFAULT_INTERVAL_MS, FRAME_BYTES, ROWS, type Fingerprint } from "../src/lib/fingerprint.ts";

// Fingerprints a video with ffmpeg: one COLS x ROWS greyscale frame per interval,
// taken mid-interval so a cut trimmed by whole seconds lines up with its parent.
// Runs where ffmpeg is (the fingerprinter container, or a laptop), reading a
// path or an https URL.

const run = (command: string, args: string[], onData?: (chunk: Buffer) => void) =>
	new Promise<string>((resolve, reject) => {
		const child = spawn(command, args, { stdio: ["ignore", "pipe", "pipe"] });
		let stderr = "";
		child.stderr.on("data", (d: Buffer) => (stderr += d.toString()));
		const out: Buffer[] = [];
		child.stdout.on("data", (d: Buffer) => (onData ? onData(d) : out.push(d)));
		child.on("error", reject);
		child.on("close", (code) => (code === 0 ? resolve(Buffer.concat(out).toString()) : reject(new Error(`${command} exited ${code}: ${stderr.trim().slice(-500)}`))));
	});

export const probeSeconds = async (input: string): Promise<number> => {
	const seconds = Number((await run("ffprobe", ["-v", "error", "-select_streams", "v:0", "-show_entries", "format=duration", "-of", "csv=p=0", input])).trim());
	if (!Number.isFinite(seconds) || seconds <= 0) throw new Error("Couldn't read the video's duration");
	return seconds;
};

export const extractFingerprint = async (input: string, intervalMs = DEFAULT_INTERVAL_MS): Promise<Fingerprint> => {
	const seconds = await probeSeconds(input);
	const count = Math.max(1, Math.floor((seconds * 1000) / intervalMs));
	const luma = new Uint8Array(count * FRAME_BYTES);
	let filled = 0;
	// Shift time back by half an interval so output frame k is the one showing at the middle of interval k (round=up; checked against `ffmpeg -ss` for exact frames).
	const filter = [
		`setpts=PTS-${intervalMs / 2000}/TB`,
		`fps=${1000 / intervalMs}:round=up`,
		`scale=${COLS}:${ROWS}:flags=area:in_range=auto:out_range=full`,
		"format=gray",
	].join(",");
	await run("ffmpeg", ["-v", "error", "-nostdin", "-i", input, "-map", "0:v:0", "-an", "-sn", "-vf", filter, "-f", "rawvideo", "-"], (chunk) => {
		const room = luma.length - filled;
		if (room > 0) luma.set(chunk.subarray(0, room), filled);
		filled += chunk.length;
	});
	const frames = Math.floor(filled / FRAME_BYTES);
	if (frames < 1) throw new Error("ffmpeg produced no frames");
	// A frame or two short at the very end: repeat the last one so the length matches the duration.
	for (let f = frames; f < count; f++) luma.copyWithin(f * FRAME_BYTES, (frames - 1) * FRAME_BYTES, frames * FRAME_BYTES);
	return { intervalMs, count, luma };
};
