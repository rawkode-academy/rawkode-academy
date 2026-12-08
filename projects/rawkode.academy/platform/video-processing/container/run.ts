import { spawn } from "node:child_process";

/** Runs a command; resolves with its stdout, rejects with the tail of its stderr. */
export const run = (command: string, args: string[]): Promise<string> =>
	new Promise((resolve, reject) => {
		const child = spawn(command, args, { stdio: ["ignore", "pipe", "pipe"] });
		let stderr = "";
		const out: Buffer[] = [];
		child.stdout.on("data", (chunk: Buffer) => out.push(chunk));
		child.stderr.on("data", (chunk: Buffer) => (stderr = (stderr + chunk.toString()).slice(-4000)));
		child.on("error", reject);
		child.on("close", (code) => (code === 0 ? resolve(Buffer.concat(out).toString()) : reject(new Error(`${command} exited ${code}: ${stderr.trim().slice(-1500)}`))));
	});

export interface Probe {
	width: number;
	height: number;
	seconds: number;
}

export const probe = async (input: string): Promise<Probe> => {
	const raw = await run("ffprobe", ["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=width,height:format=duration", "-of", "json", input]);
	const parsed = JSON.parse(raw) as { streams?: { width?: number; height?: number }[]; format?: { duration?: string } };
	const stream = parsed.streams?.[0];
	if (!stream?.width || !stream?.height) throw new Error("Could not find a video stream or its resolution");
	return { width: stream.width, height: stream.height, seconds: Number(parsed.format?.duration ?? 0) };
};

/** Flags that let ffmpeg read a long object over HTTP and survive a dropped connection. */
export const httpInput = (url: string): string[] => ["-reconnect", "1", "-reconnect_streamed", "1", "-reconnect_delay_max", "10", "-i", url];

// -nostats keeps the progress line out of the error tail; -v info keeps the lines that say what failed (an HTTP status, a codec).
export const ffmpeg = (args: string[]): Promise<string> => run("ffmpeg", ["-nostdin", "-hide_banner", "-nostats", "-v", "info", ...args]);
