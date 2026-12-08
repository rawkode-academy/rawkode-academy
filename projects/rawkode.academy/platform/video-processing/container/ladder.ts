// The HLS ladder: which renditions a source gets and the master playlist that
// lists them. Plain functions, tested without ffmpeg.

export interface Preset {
	resolution: number;
	/** kbit/s. Advertised in the master playlist; the encode itself is constant quality (-crf 20). */
	bitrate: number;
}

export const PRESETS: Preset[] = [
	{ resolution: 2160, bitrate: 15000 },
	{ resolution: 1440, bitrate: 10000 },
	{ resolution: 1080, bitrate: 8000 },
	{ resolution: 720, bitrate: 5000 },
	{ resolution: 480, bitrate: 2500 },
	{ resolution: 360, bitrate: 1000 },
];

/** The renditions a source of this height gets: every preset no taller than it, or its own height when it is shorter than all of them. */
export const ladderFor = (sourceHeight: number): Preset[] => {
	const suitable = PRESETS.filter((preset) => preset.resolution <= sourceHeight);
	if (suitable.length > 0) return suitable;
	return [{ resolution: sourceHeight - (sourceHeight % 2), bitrate: PRESETS[PRESETS.length - 1]!.bitrate }];
};

/** The width ffmpeg gives scale=-2:<height>: the source's aspect ratio, rounded to an even number. */
export const renditionWidth = (sourceWidth: number, sourceHeight: number, height: number): number => Math.round(((sourceWidth * height) / sourceHeight) / 2) * 2;

export interface Rendition {
	preset: Preset;
	width: number;
	/** Where the rendition's playlist and segments live relative to the output prefix. */
	directory: string;
}

export const renditionsFor = (sourceWidth: number, sourceHeight: number): Rendition[] =>
	ladderFor(sourceHeight).map((preset) => ({ preset, width: renditionWidth(sourceWidth, sourceHeight, preset.resolution), directory: `${preset.resolution}p` }));

export const masterPlaylist = (renditions: Rendition[]): string => {
	const lines = ["#EXTM3U", "#EXT-X-VERSION:3"];
	for (const { preset, width, directory } of [...renditions].sort((a, b) => b.preset.resolution - a.preset.resolution)) {
		lines.push(`#EXT-X-STREAM-INF:BANDWIDTH=${preset.bitrate * 1000},RESOLUTION=${width}x${preset.resolution}`, `${directory}/stream.m3u8`);
	}
	return lines.join("\n");
};

/**
 * One ffmpeg process for the whole ladder: the source is decoded once and split
 * into every rendition, instead of once per rendition. Each rendition is the
 * same encode as before (libx264 veryfast, CRF 20, 4 second segments on a 48 frame GOP).
 */
export const ffmpegLadderArgs = (inputArgs: string[], renditions: Rendition[], workDir: string): string[] => {
	const split = renditions.length === 1 ? "[0:v:0]null[s0]" : `[0:v:0]split=${renditions.length}${renditions.map((_, i) => `[s${i}]`).join("")}`;
	const scales = renditions.map((r, i) => `[s${i}]scale=-2:${r.preset.resolution}[v${i}]`);
	const args = [...inputArgs, "-filter_complex", [split, ...scales].join(";")];
	renditions.forEach((r, i) => {
		args.push(
			"-map", `[v${i}]`,
			"-map", "0:a:0?",
			"-c:v", "libx264",
			"-b:v", `${r.preset.bitrate}k`,
			"-preset", "veryfast",
			"-crf", "20",
			"-g", "48",
			"-keyint_min", "48",
			"-sc_threshold", "0",
			"-c:a", "aac",
			"-b:a", "128k",
			"-f", "hls",
			"-hls_time", "4",
			"-hls_playlist_type", "vod",
			"-hls_segment_filename", `${workDir}/${r.directory}/%04d.ts`,
			`${workDir}/${r.directory}/stream.m3u8`,
		);
	});
	return args;
};
