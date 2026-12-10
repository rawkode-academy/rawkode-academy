import { rm } from "node:fs/promises";
import type { Gateway } from "./gateway.ts";
import { ffmpeg, httpInput } from "./run.ts";

/** Extracts the audio of an object as 192 kbit/s 44.1 kHz MP3 and uploads it. */
export const extractMp3 = async (gateway: Gateway, sourceKey: string, outputKey: string, workDir: string): Promise<void> => {
	const local = `${workDir}/audio.mp3`;
	try {
		console.log(`Extracting the audio of ${sourceKey}`);
		await ffmpeg([...httpInput(gateway.url(sourceKey)), "-vn", "-acodec", "libmp3lame", "-ab", "192k", "-ar", "44100", "-y", local]);
		console.log(`Uploading ${outputKey}`);
		await gateway.putFile(outputKey, local);
	} finally {
		await rm(local, { force: true });
	}
};
