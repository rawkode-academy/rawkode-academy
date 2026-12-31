import type { TraceMap } from "@jridgewell/trace-mapping";
import { scrubText, templatePath } from "@rawkodeacademy/worker-telemetry/scrub";
import { lookupBreakpadAddress, parseBreakpadSym, type BreakpadTable } from "./breakpad";
import { buildSymbolKey, normalizeRelAddr } from "./keys";
import type { R2Store } from "./r2";
import { parseJsSourceMap, resolveJsPosition } from "./sourcemap";

export interface RawFrame {
	file?: unknown;
	fn?: unknown;
	line?: unknown;
	col?: unknown;
	in_app?: unknown;
	debug_id?: unknown;
	rel_addr?: unknown;
}

export interface ErrorRecord {
	event_id?: unknown;
	project: unknown;
	release: unknown;
	frames: string | RawFrame[];
}

export interface SymbolicatedFrame {
	status: "resolved" | "unresolved";
	reason?: string;
	file: string;
	fn: string;
	line: number | null;
	col: number | null;
	in_app: boolean;
	debug_id?: string;
	rel_addr?: string;
}

type ParsedArtifact =
	| { kind: "js"; map: TraceMap }
	| { kind: "native"; table: BreakpadTable }
	| { kind: "invalid" };

const ansiEscape = /\x1b\[[0-9;?]*[ -/]*[@-~]/g;
const controlChars = /[\x00-\x1f\x7f]/g;

function safeIntOrNull(value: unknown): number | null {
	return typeof value === "number" && Number.isSafeInteger(value) && value >= 0 ? value : null;
}

function sanitizeMetadata(value: unknown): string {
	if (typeof value !== "string") return "";
	return scrubText(value.replace(ansiEscape, "").replace(controlChars, ""), 128).trim();
}

function sanitizeRawFrame(raw: RawFrame): {
	file: string;
	fn: string;
	line: number | null;
	col: number | null;
	in_app: boolean;
} {
	return {
		file: typeof raw.file === "string" && raw.file.length > 0 ? templatePath(raw.file, 200) : "",
		fn: scrubText(raw.fn, 256),
		line: safeIntOrNull(raw.line),
		col: safeIntOrNull(raw.col),
		in_app: raw.in_app === true,
	};
}

export class Symbolicator {
	private readonly cache = new Map<string, ParsedArtifact | null>();

	constructor(private readonly store: R2Store) {}

	async symbolicateFrame(
		project: unknown,
		release: unknown,
		raw: RawFrame,
	): Promise<SymbolicatedFrame> {
		const fallback = sanitizeRawFrame(raw);
		const isNative = raw.rel_addr !== undefined && raw.rel_addr !== null && raw.rel_addr !== "";
		const hasDebugId =
			raw.debug_id !== undefined && raw.debug_id !== null && raw.debug_id !== "";

		if (!hasDebugId) {
			return { status: "unresolved", reason: "missing_debug_id", ...fallback };
		}

		const kind = isNative ? "native" : "js";
		const validated = buildSymbolKey({
			kind,
			project,
			release,
			debug_id: raw.debug_id,
		});
		if (!validated.ok) {
			return { status: "unresolved", reason: "invalid_key", ...fallback };
		}

		let relAddr: string | undefined;
		if (kind === "native") {
			relAddr = normalizeRelAddr(raw.rel_addr);
			if (!relAddr) {
				return {
					status: "unresolved",
					reason: "invalid_rel_addr",
					...fallback,
					debug_id: validated.debug_id,
				};
			}
		}

		let artifact: ParsedArtifact | null;
		if (this.cache.has(validated.key)) {
			artifact = this.cache.get(validated.key) ?? null;
		} else {
			const bytes = await this.store.get(validated);
			if (!bytes) {
				artifact = null;
			} else {
				try {
					artifact =
						kind === "js"
							? { kind: "js", map: parseJsSourceMap(bytes) }
							: { kind: "native", table: parseBreakpadSym(bytes) };
				} catch {
					artifact = { kind: "invalid" };
				}
			}
			this.cache.set(validated.key, artifact);
		}

		if (artifact === null) {
			return {
				status: "unresolved",
				reason: "missing_artifact",
				...fallback,
				debug_id: validated.debug_id,
				...(relAddr ? { rel_addr: relAddr } : {}),
			};
		}
		if (artifact.kind === "invalid") {
			return {
				status: "unresolved",
				reason: "invalid_artifact",
				...fallback,
				debug_id: validated.debug_id,
				...(relAddr ? { rel_addr: relAddr } : {}),
			};
		}

		if (artifact.kind === "native") {
			const resolved = lookupBreakpadAddress(artifact.table, relAddr!);
			if (!resolved) {
				return {
					status: "unresolved",
					reason: "no_match",
					...fallback,
					debug_id: validated.debug_id,
					rel_addr: relAddr,
				};
			}
			return {
				status: "resolved",
				file: resolved.file ?? fallback.file,
				fn: resolved.fn || fallback.fn,
				line: resolved.line ?? fallback.line,
				col: fallback.col,
				in_app: fallback.in_app,
				debug_id: validated.debug_id,
				rel_addr: relAddr,
			};
		}

		if (fallback.line === null || fallback.line < 1) {
			return {
				status: "unresolved",
				reason: "missing_line",
				...fallback,
				debug_id: validated.debug_id,
			};
		}
		const resolved = resolveJsPosition(artifact.map, fallback.line, fallback.col);
		if (!resolved) {
			return {
				status: "unresolved",
				reason: "no_match",
				...fallback,
				debug_id: validated.debug_id,
			};
		}
		return {
			status: "resolved",
			file: resolved.file,
			fn: resolved.fn || fallback.fn,
			line: resolved.line,
			col: resolved.col,
			in_app: fallback.in_app,
			debug_id: validated.debug_id,
		};
	}

	async symbolicateError(record: ErrorRecord): Promise<{
		event_id?: string;
		project: string;
		release: string;
		frames: SymbolicatedFrame[];
	}> {
		let parsedFrames: RawFrame[] = [];
		if (Array.isArray(record.frames)) {
			parsedFrames = record.frames;
		} else if (typeof record.frames === "string") {
			try {
				const raw = JSON.parse(record.frames) as unknown;
				if (Array.isArray(raw)) parsedFrames = raw as RawFrame[];
			} catch {
				parsedFrames = [];
			}
		}
		const frames: SymbolicatedFrame[] = [];
		for (const frame of parsedFrames) {
			const normalized =
				frame && typeof frame === "object" && !Array.isArray(frame)
					? (frame as RawFrame)
					: {};
			frames.push(await this.symbolicateFrame(record.project, record.release, normalized));
		}
		const safeEventId = sanitizeMetadata(record.event_id);
		return {
			...(safeEventId ? { event_id: safeEventId } : {}),
			project: sanitizeMetadata(record.project) || "unknown",
			release: sanitizeMetadata(record.release) || "unknown",
			frames,
		};
	}
}
