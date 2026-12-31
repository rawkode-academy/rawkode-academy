import { gzipSync } from "node:zlib";
import { normalizeDebugId } from "@rawkodeacademy/worker-telemetry/scrub";
import { buildSymbolKey, type SymbolKind } from "./keys";
import type { R2Store } from "./r2";

export type PathRemap = readonly [string, string];

export interface PrepareOptions {
	debugId?: string;
	remaps?: readonly PathRemap[];
}

export interface UploadOptions extends PrepareOptions {
	kind: SymbolKind;
	project: string;
	release: string;
	input: string;
}

const maxSectionDepth = 8;

const localPathPatterns: readonly RegExp[] = [
	/^\//,
	/^[A-Za-z]:[\\/]/,
	/^\\\\/,
	/^[A-Za-z][A-Za-z0-9+.-]*:\/\//i,
];

function hasUnremappedLocalPath(path: string): boolean {
	return localPathPatterns.some((pattern) => pattern.test(path));
}

function sortRemaps(remaps: readonly PathRemap[]): PathRemap[] {
	return remaps
		.filter(([from]) => from.length > 0)
		.sort((a, b) => b[0].length - a[0].length);
}

function applyPathRemaps(path: string, sortedRemaps: readonly PathRemap[]): string {
	for (const [from, to] of sortedRemaps) {
		if (path.startsWith(from)) {
			return to + path.slice(from.length);
		}
	}
	return path;
}

function joinSourceRoot(sourceRoot: string, source: string): string {
	if (!sourceRoot || hasUnremappedLocalPath(source)) {
		return source;
	}
	return sourceRoot.endsWith("/") || sourceRoot.endsWith("\\")
		? `${sourceRoot}${source}`
		: `${sourceRoot}/${source}`;
}

function sanitizeSourcePath(raw: string, sortedRemaps: readonly PathRemap[]): string {
	const mapped = applyPathRemaps(raw, sortedRemaps);
	if (hasUnremappedLocalPath(mapped)) {
		throw new Error(
			`Unremapped local build path "${mapped}"; pass --remap-path-prefix <from>=<to>`,
		);
	}
	return mapped;
}

function isNonNegSafeInt(value: unknown): value is number {
	return typeof value === "number" && Number.isSafeInteger(value) && value >= 0;
}

function sanitizeSourceMapObject(
	raw: Record<string, unknown>,
	sortedRemaps: readonly PathRemap[],
	requireDebugId: boolean,
	overrideDebugId?: string,
	depth = 0,
): { sanitized: Record<string, unknown>; debugId?: string } {
	if (depth > maxSectionDepth) {
		throw new Error("Source map sections exceed maximum nesting depth");
	}
	if (raw.version !== 3) {
		throw new Error("Source map version must be 3");
	}
	const embeddedRaw = raw.debugId ?? raw.debug_id;
	const embedded = embeddedRaw !== undefined ? normalizeDebugId(embeddedRaw) : undefined;
	if (embeddedRaw !== undefined && !embedded) {
		throw new Error("Embedded source map debugId is invalid");
	}
	const supplied = overrideDebugId !== undefined ? normalizeDebugId(overrideDebugId) : undefined;
	if (overrideDebugId !== undefined && !supplied) {
		throw new Error("Supplied --debug-id is invalid");
	}
	if (embedded && supplied && embedded !== supplied) {
		throw new Error("Supplied --debug-id conflicts with embedded source map debugId");
	}
	const debugId = supplied ?? embedded;
	if (requireDebugId && !debugId) {
		throw new Error("Source map requires a valid debugId (embedded or via --debug-id)");
	}

	const out: Record<string, unknown> = { version: 3 };
	if (typeof raw.file === "string") {
		out.file = sanitizeSourcePath(raw.file, sortedRemaps);
	}
	if (Array.isArray(raw.sections)) {
		const sections: Array<{ offset: { line: number; column: number }; map: Record<string, unknown> }> = [];
		for (const section of raw.sections) {
			if (!section || typeof section !== "object" || Array.isArray(section)) {
				throw new Error("Invalid indexed source map section");
			}
			const sec = section as Record<string, unknown>;
			if (!sec.offset || typeof sec.offset !== "object" || Array.isArray(sec.offset)) {
				throw new Error("Indexed source map section missing offset object");
			}
			const off = sec.offset as Record<string, unknown>;
			if (!isNonNegSafeInt(off.line) || !isNonNegSafeInt(off.column)) {
				throw new Error("Indexed source map section offset must have non-negative integer line and column");
			}
			if (!sec.map || typeof sec.map !== "object" || Array.isArray(sec.map)) {
				throw new Error("Indexed source map section missing map object");
			}
			sections.push({
				offset: { line: off.line, column: off.column },
				map: sanitizeSourceMapObject(
					sec.map as Record<string, unknown>,
					sortedRemaps,
					false,
					undefined,
					depth + 1,
				).sanitized,
			});
		}
		out.sections = sections;
	} else {
		if (!Array.isArray(raw.sources) || !raw.sources.every((s) => typeof s === "string")) {
			throw new Error("Source map must contain a string sources array");
		}
		if (typeof raw.mappings !== "string") {
			throw new Error("Source map must contain a string mappings field");
		}
		if (raw.sourceRoot !== undefined && raw.sourceRoot !== null && typeof raw.sourceRoot !== "string") {
			throw new Error("Source map sourceRoot must be a string");
		}
		const sourceRoot = typeof raw.sourceRoot === "string" ? raw.sourceRoot : "";
		out.sources = (raw.sources as string[]).map((src) =>
			sanitizeSourcePath(joinSourceRoot(sourceRoot, src), sortedRemaps),
		);
		out.names = Array.isArray(raw.names)
			? (raw.names as unknown[]).filter((n): n is string => typeof n === "string")
			: [];
		out.mappings = raw.mappings;
		if (Array.isArray(raw.ignoreList)) {
			out.ignoreList = (raw.ignoreList as unknown[]).filter(
				(n): n is number => typeof n === "number" && Number.isInteger(n) && n >= 0,
			);
		}
	}
	if (debugId) {
		out.debugId = debugId;
	}
	// sourcesContent and sourceRoot (folded into sources[]) are intentionally omitted.
	return { sanitized: out, debugId };
}

export function prepareJsSourceMap(
	rawText: string,
	options: PrepareOptions = {},
): { debugId: string; sanitizedJson: string; gzipped: Uint8Array } {
	let parsed: unknown;
	try {
		parsed = JSON.parse(rawText);
	} catch {
		throw new Error("Invalid JSON in source map file");
	}
	if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
		throw new Error("Source map root must be a JSON object");
	}
	const sortedRemaps = sortRemaps(options.remaps ?? []);
	const { sanitized, debugId } = sanitizeSourceMapObject(
		parsed as Record<string, unknown>,
		sortedRemaps,
		true,
		options.debugId,
	);
	const sanitizedJson = JSON.stringify(sanitized);
	return {
		debugId: debugId!,
		sanitizedJson,
		gzipped: new Uint8Array(gzipSync(Buffer.from(sanitizedJson, "utf8"), { level: 9 })),
	};
}

function moduleIdToDebugId(moduleId: string): string | undefined {
	if (/^[0-9a-f]{33,40}$/i.test(moduleId)) {
		const lower = moduleId.toLowerCase();
		const uuid = `${lower.slice(0, 8)}-${lower.slice(8, 12)}-${lower.slice(12, 16)}-${lower.slice(16, 20)}-${lower.slice(20, 32)}`;
		return normalizeDebugId(`${uuid}-${lower.slice(32)}`);
	}
	if (/^[0-9a-f]{32}$/i.test(moduleId)) {
		const lower = moduleId.toLowerCase();
		return normalizeDebugId(
			`${lower.slice(0, 8)}-${lower.slice(8, 12)}-${lower.slice(12, 16)}-${lower.slice(16, 20)}-${lower.slice(20, 32)}`,
		);
	}
	return normalizeDebugId(moduleId);
}

export function prepareNativeSym(
	rawText: string,
	options: PrepareOptions = {},
): { debugId: string; sanitizedText: string; gzipped: Uint8Array } {
	const sortedRemaps = sortRemaps(options.remaps ?? []);
	const lines = rawText.split(/\r?\n/);
	const firstIdx = lines.findIndex((line) => line.trim().length > 0);
	if (firstIdx < 0) {
		throw new Error("Breakpad .sym file is empty");
	}
	const headerMatch = /^MODULE\s+\S+\s+\S+\s+([0-9A-Za-z-]+)\s+\S+/.exec(lines[firstIdx]!.trim());
	if (!headerMatch) {
		throw new Error("Breakpad .sym file must begin with a valid MODULE header");
	}
	const embedded = moduleIdToDebugId(headerMatch[1]!);
	if (!embedded) {
		throw new Error("Breakpad MODULE debug identifier is invalid");
	}
	let supplied: string | undefined;
	if (options.debugId !== undefined) {
		supplied = normalizeDebugId(options.debugId);
		if (!supplied) {
			throw new Error("Supplied --debug-id is invalid");
		}
		const rawModuleLower = headerMatch[1]!.toLowerCase();
		if (supplied !== embedded && supplied !== rawModuleLower) {
			throw new Error("Supplied --debug-id conflicts with Breakpad MODULE header ID");
		}
	}
	const debugId = supplied ?? embedded;

	const outLines: string[] = [];
	for (const line of lines) {
		const fileMatch = /^\s*(FILE\s+\d+\s+)(.+)$/.exec(line);
		if (fileMatch) {
			const cleanedPath = sanitizeSourcePath(fileMatch[2]!.trim(), sortedRemaps);
			outLines.push(`${fileMatch[1]!}${cleanedPath}`);
			continue;
		}
		outLines.push(line);
	}
	const sanitizedText = outLines.join("\n");
	return {
		debugId,
		sanitizedText,
		gzipped: new Uint8Array(gzipSync(Buffer.from(sanitizedText, "utf8"), { level: 9 })),
	};
}

export async function uploadSymbol(
	store: R2Store,
	options: UploadOptions,
): Promise<{ key: string; debugId: string; rawBytes: number; gzipBytes: number }> {
	const prepared =
		options.kind === "js"
			? prepareJsSourceMap(options.input, { debugId: options.debugId, remaps: options.remaps })
			: prepareNativeSym(options.input, { debugId: options.debugId, remaps: options.remaps });
	const validated = buildSymbolKey({
		kind: options.kind,
		project: options.project,
		release: options.release,
		debug_id: prepared.debugId,
	});
	if (!validated.ok) {
		throw new Error(`Invalid symbol key (${validated.reason})`);
	}
	const rawBytes = Buffer.byteLength(
		options.kind === "js"
			? (prepared as { sanitizedJson: string }).sanitizedJson
			: (prepared as { sanitizedText: string }).sanitizedText,
		"utf8",
	);
	const contentType = options.kind === "js" ? "application/json" : "text/plain";
	await store.put(validated, prepared.gzipped, contentType);
	return {
		key: validated.key,
		debugId: validated.debug_id,
		rawBytes,
		gzipBytes: prepared.gzipped.byteLength,
	};
}
