import { spawn } from "node:child_process";
import { BANDS, SAMPLE_RATE, bandLevels, type AudioFingerprint } from "../src/lib/audio-fingerprint.ts";

// Fingerprints a video's sound with ffmpeg: mono 16 kHz PCM, one row of band
// levels per second (see src/lib/audio-fingerprint.ts). A cut with no audio
// track gives an empty fingerprint, so it isn't asked for again.

export const extractAudioFingerprint = (input: string, intervalMs = 1000): Promise<AudioFingerprint> =>
	new Promise((resolve, reject) => {
		const perInterval = Math.round((SAMPLE_RATE * intervalMs) / 1000);
		const child = spawn("ffmpeg", ["-v", "error", "-nostdin", "-i", input, "-map", "0:a:0?", "-vn", "-sn", "-ac", "1", "-ar", String(SAMPLE_RATE), "-f", "s16le", "-"], { stdio: ["ignore", "pipe", "pipe"] });
		let stderr = "";
		child.stderr.on("data", (d: Buffer) => (stderr += d.toString()));
		const rows: Uint8Array[] = [];
		let window = new Float32Array(perInterval);
		let filled = 0;
		let carry: Buffer = Buffer.alloc(0);
		child.stdout.on("data", (chunk: Buffer) => {
			const data = carry.length > 0 ? Buffer.concat([carry, chunk]) : chunk;
			const usable = data.length - (data.length % 2);
			carry = data.subarray(usable);
			for (let at = 0; at < usable; at += 2) {
				window[filled++] = data.readInt16LE(at) / 32768;
				if (filled === perInterval) {
					rows.push(bandLevels(window));
					filled = 0;
				}
			}
		});
		child.on("error", reject);
		child.on("close", (code) => {
			if (code !== 0) return reject(new Error(`ffmpeg exited ${code}: ${stderr.trim().slice(-500)}`));
			// A partial last second is kept if it is at least half a second; shorter is dropped.
			if (filled >= perInterval / 2) rows.push(bandLevels(window.subarray(0, filled)));
			const bands = new Uint8Array(rows.length * BANDS);
			rows.forEach((row, i) => bands.set(row, i * BANDS));
			resolve({ intervalMs, count: rows.length, bands });
		});
	});
