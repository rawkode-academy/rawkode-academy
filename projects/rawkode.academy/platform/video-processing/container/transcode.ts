import { spawn } from "node:child_process";
import { mkdir, readdir, rm, writeFile } from "node:fs/promises";
import type { TranscodeSpec } from "../src/contracts.ts";
import type { Gateway } from "./gateway.ts";
import { extractMp3 } from "./mp3.ts";
import { ffmpeg, httpInput, probe } from "./run.ts";
import { ffmpegLadderArgs, masterPlaylist, renditionsFor, type Rendition } from "./ladder.ts";

// One transcode: the source object in, under outputPrefix out:
//   original.mkv, original.mp3, <height>p/stream.m3u8 + segments, stream.m3u8.
// The source is read over HTTP and never stored whole, and HLS segments are
// uploaded and deleted as ffmpeg finishes them, so a multi-hour recording does
// not need a disk as big as its output (the container has 20 GB).

const UPLOAD_CONCURRENCY = 8;
const POLL_MS = 2000;

const pool = async <T>(items: T[], limit: number, task: (item: T) => Promise<void>): Promise<void> => {
	const queue = [...items];
	await Promise.all(Array.from({ length: Math.min(limit, queue.length) }, async () => {
		for (let item = queue.shift(); item !== undefined; item = queue.shift()) await task(item);
	}));
};

/** Puts original.mkv at the output prefix: a server-side copy when the source already is Matroska, otherwise a remux. */
const normalise = async (gateway: Gateway, spec: TranscodeSpec, workDir: string): Promise<void> => {
	const target = `${spec.outputPrefix}original.mkv`;
	if (spec.sourceKey === target) return;
	if (spec.sourceFormat === "mkv") {
		console.log(`Copying ${spec.sourceKey} to ${target}`);
		await gateway.copy(spec.sourceKey, target);
		return;
	}
	const local = `${workDir}/original.mkv`;
	try {
		console.log(`Remuxing ${spec.sourceKey} to ${target}`);
		await ffmpeg([...httpInput(gateway.url(spec.sourceKey)), "-map", "0", "-c", "copy", "-y", local]);
		await gateway.putFile(target, local);
	} finally {
		await rm(local, { force: true });
	}
};

const encodeLadder = async (gateway: Gateway, spec: TranscodeSpec, renditions: Rendition[], workDir: string): Promise<void> => {
	for (const rendition of renditions) await mkdir(`${workDir}/${rendition.directory}`, { recursive: true });
	const args = ["-nostdin", "-hide_banner", "-v", "warning", "-stats_period", "60", ...ffmpegLadderArgs(httpInput(gateway.url(spec.sourceKey)), renditions, workDir)];
	console.log(`Encoding ${renditions.map((r) => `${r.directory}`).join(", ")}`);
	const child = spawn("ffmpeg", args, { stdio: ["ignore", "inherit", "pipe"] });
	let stderr = "";
	child.stderr.on("data", (chunk: Buffer) => {
		process.stderr.write(chunk);
		stderr = (stderr + chunk.toString()).slice(-4000);
	});
	let exitCode: number | null | undefined;
	const exited = new Promise<void>((resolve, reject) => {
		child.on("error", reject);
		child.on("close", (code) => {
			exitCode = code;
			resolve();
		});
	});

	const uploadedSegments = new Map<string, number>();
	/** Uploads every finished segment. While ffmpeg runs, the newest .ts of a rendition is still being written, so it waits. */
	const pump = async (final: boolean): Promise<void> => {
		const ready: { directory: string; name: string }[] = [];
		for (const { directory } of renditions) {
			const names = (await readdir(`${workDir}/${directory}`)).filter((name) => name.endsWith(".ts")).sort();
			for (const name of final ? names : names.slice(0, -1)) ready.push({ directory, name });
		}
		await pool(ready, UPLOAD_CONCURRENCY, async ({ directory, name }) => {
			const path = `${workDir}/${directory}/${name}`;
			await gateway.putFile(`${spec.outputPrefix}${directory}/${name}`, path);
			await rm(path);
			uploadedSegments.set(directory, (uploadedSegments.get(directory) ?? 0) + 1);
		});
	};

	let failure: unknown;
	const uploading = (async () => {
		try {
			while (exitCode === undefined) {
				await pump(false);
				await Promise.race([exited, new Promise((resolve) => setTimeout(resolve, POLL_MS))]);
			}
		} catch (error) {
			failure = error;
			child.kill("SIGKILL");
		}
	})();
	await exited;
	await uploading;
	if (failure) throw failure;
	if (exitCode !== 0) throw new Error(`ffmpeg exited ${exitCode}: ${stderr.trim().slice(-800)}`);

	await pump(true);
	for (const { directory } of renditions) await gateway.putFile(`${spec.outputPrefix}${directory}/stream.m3u8`, `${workDir}/${directory}/stream.m3u8`);
	console.log(`Uploaded ${[...uploadedSegments].map(([directory, count]) => `${count} ${directory} segments`).join(", ")}`);
};

export const transcode = async (gateway: Gateway, spec: TranscodeSpec, workDir: string): Promise<void> => {
	const started = Date.now();
	const seconds = () => Math.round((Date.now() - started) / 1000);
	const source = await probe(gateway.url(spec.sourceKey));
	console.log(`Source ${source.width}x${source.height}, ${Math.round(source.seconds)}s`);

	await normalise(gateway, spec, workDir);
	console.log(`original.mkv in place after ${seconds()}s`);
	await extractMp3(gateway, spec.sourceKey, `${spec.outputPrefix}original.mp3`, workDir);
	console.log(`original.mp3 in place after ${seconds()}s`);

	const renditions = renditionsFor(source.width, source.height);
	await encodeLadder(gateway, spec, renditions, workDir);
	console.log(`Ladder encoded after ${seconds()}s`);

	// The master playlist goes last: a video is playable only once every rendition it lists is in place.
	const playlist = `${workDir}/stream.m3u8`;
	await writeFile(playlist, masterPlaylist(renditions));
	await gateway.putFile(`${spec.outputPrefix}stream.m3u8`, playlist);
	console.log(`Transcoded ${spec.videoId} in ${seconds()}s`);
};
