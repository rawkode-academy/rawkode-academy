import { gunzipSync } from "node:zlib";
import { originalPositionFor, TraceMap, type EncodedSourceMap } from "@jridgewell/trace-mapping";
import { scrubText } from "@rawkodeacademy/worker-telemetry/scrub";

const maxSourceMapBytes = 32 * 1024 * 1024;
const controlChars = /[\x00-\x1f\x7f]/g;

export interface ResolvedJsPosition {
	file: string;
	line: number;
	col: number | null;
	fn: string | null;
}

export function sanitizeDisplayPath(value: string): string {
	return scrubText(value.replace(controlChars, ""), 256);
}

export function parseJsSourceMap(gzipped: Uint8Array): TraceMap {
	const text = gunzipSync(Buffer.from(gzipped), {
		maxOutputLength: maxSourceMapBytes,
	}).toString("utf8");
	const parsed = JSON.parse(text) as unknown;
	if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
		throw new Error("Invalid source map JSON");
	}
	const record = parsed as Record<string, unknown>;
	if (record.version !== 3) {
		throw new Error("Unsupported source map version");
	}
	return new TraceMap(parsed as EncodedSourceMap);
}

export function resolveJsPosition(
	map: TraceMap,
	line: number,
	col: number | null,
): ResolvedJsPosition | null {
	if (!Number.isSafeInteger(line) || line < 1) return null;
	const column =
		col !== null && Number.isSafeInteger(col) && col >= 1 ? col - 1 : 0;
	const pos = originalPositionFor(map, { line, column });
	if (pos.source === null || pos.line === null) return null;
	return {
		file: sanitizeDisplayPath(pos.source),
		line: pos.line,
		col: pos.column !== null ? pos.column + 1 : null,
		fn: pos.name ? scrubText(pos.name, 256) : null,
	};
}
