import { gunzipSync } from "node:zlib";
import { scrubText } from "@rawkodeacademy/worker-telemetry/scrub";
import { normalizeRelAddr } from "./keys";
import { sanitizeDisplayPath } from "./sourcemap";

const maxSymBytes = 64 * 1024 * 1024;
const maxUint64Plus1 = 0x1_0000_0000_0000_0000n;
const hexPattern = /^[0-9a-f]{1,16}$/i;
const decPattern = /^\d+$/;

interface BreakpadLine {
	start: bigint;
	end: bigint;
	line: number;
	fileIndex: number;
}

interface BreakpadFunc {
	start: bigint;
	end: bigint;
	name: string;
	lines: BreakpadLine[];
	linePrefixMaxEnd: bigint[];
}

interface BreakpadPublic {
	address: bigint;
	name: string;
}

export interface BreakpadTable {
	files: Map<number, string>;
	funcs: BreakpadFunc[];
	funcPrefixMaxEnd: bigint[];
	publics: BreakpadPublic[];
}

export interface ResolvedNativePosition {
	fn: string;
	file: string | null;
	line: number | null;
}

function parseHexBigInt(token: string): bigint | null {
	if (!hexPattern.test(token)) return null;
	return BigInt(`0x${token}`);
}

function parseDecInt(token: string): number | null {
	if (!decPattern.test(token)) return null;
	const n = Number(token);
	return Number.isSafeInteger(n) && n >= 0 ? n : null;
}

function compareByRange(a: { start: bigint; end: bigint }, b: { start: bigint; end: bigint }): number {
	if (a.start !== b.start) return a.start < b.start ? -1 : 1;
	if (a.end !== b.end) return a.end < b.end ? -1 : 1;
	return 0;
}

function computePrefixMaxEnd(items: readonly { end: bigint }[]): bigint[] {
	const out: bigint[] = new Array(items.length);
	let maxEnd = 0n;
	for (let i = 0; i < items.length; i++) {
		if (items[i]!.end > maxEnd) maxEnd = items[i]!.end;
		out[i] = maxEnd;
	}
	return out;
}

function parseBreakpadText(text: string): BreakpadTable {
	const files = new Map<number, string>();
	const funcs: BreakpadFunc[] = [];
	const publics: BreakpadPublic[] = [];
	let currentFunc: BreakpadFunc | null = null;

	for (const rawLine of text.split(/\r?\n/)) {
		const line = rawLine.trim();
		if (!line) continue;

		if (line.startsWith("FILE ")) {
			const match = /^FILE\s+(\d+)\s+(.+)$/.exec(line);
			if (match) {
				const idx = parseDecInt(match[1]!);
				if (idx !== null) files.set(idx, match[2]!);
			}
			continue;
		}
		if (line.startsWith("FUNC ")) {
			const match = /^FUNC\s+(?:m\s+)?([0-9a-fA-F]+)\s+([0-9a-fA-F]+)\s+([0-9a-fA-F]+)\s+(.+)$/.exec(
				line,
			);
			if (match) {
				const start = parseHexBigInt(match[1]!);
				const size = parseHexBigInt(match[2]!);
				const paramSize = parseHexBigInt(match[3]!);
				if (
					start !== null &&
					size !== null &&
					paramSize !== null &&
					size > 0n &&
					start + size <= maxUint64Plus1
				) {
					currentFunc = {
						start,
						end: start + size,
						name: match[4]!,
						lines: [],
						linePrefixMaxEnd: [],
					};
					funcs.push(currentFunc);
					continue;
				}
			}
			currentFunc = null;
			continue;
		}
		if (line.startsWith("PUBLIC ")) {
			currentFunc = null;
			const match = /^PUBLIC\s+(?:m\s+)?([0-9a-fA-F]+)\s+([0-9a-fA-F]+)\s+(.+)$/.exec(line);
			if (match) {
				const address = parseHexBigInt(match[1]!);
				const paramSize = parseHexBigInt(match[2]!);
				if (address !== null && paramSize !== null) {
					publics.push({ address, name: match[3]! });
				}
			}
			continue;
		}
		if (
			line.startsWith("MODULE ") ||
			line.startsWith("INFO ") ||
			line.startsWith("STACK ") ||
			line.startsWith("INLINE")
		) {
			if (line.startsWith("STACK ") || line.startsWith("MODULE ")) currentFunc = null;
			continue;
		}
		if (currentFunc) {
			const match = /^([0-9a-fA-F]+)\s+([0-9a-fA-F]+)\s+(\d+)\s+(\d+)$/.exec(line);
			if (match) {
				const start = parseHexBigInt(match[1]!);
				const size = parseHexBigInt(match[2]!);
				const lineNo = parseDecInt(match[3]!);
				const fileIndex = parseDecInt(match[4]!);
				if (
					start !== null &&
					size !== null &&
					size > 0n &&
					start + size <= maxUint64Plus1 &&
					lineNo !== null &&
					fileIndex !== null
				) {
					currentFunc.lines.push({
						start,
						end: start + size,
						line: lineNo,
						fileIndex,
					});
				}
			}
		}
	}

	funcs.sort(compareByRange);
	for (const fn of funcs) {
		fn.lines.sort(compareByRange);
		fn.linePrefixMaxEnd = computePrefixMaxEnd(fn.lines);
	}
	const funcPrefixMaxEnd = computePrefixMaxEnd(funcs);
	publics.sort((a, b) => (a.address < b.address ? -1 : a.address > b.address ? 1 : 0));
	return { files, funcs, funcPrefixMaxEnd, publics };
}

export function parseBreakpadSym(gzipped: Uint8Array): BreakpadTable {
	const text = gunzipSync(Buffer.from(gzipped), {
		maxOutputLength: maxSymBytes,
	}).toString("utf8");
	return parseBreakpadText(text);
}

function findRightmostIndex<T>(
	items: readonly T[],
	valueOf: (item: T) => bigint,
	target: bigint,
): number {
	let lo = 0;
	let hi = items.length - 1;
	let candidate = -1;
	while (lo <= hi) {
		const mid = (lo + hi) >>> 1;
		const v = valueOf(items[mid]!);
		if (v <= target) {
			candidate = mid;
			lo = mid + 1;
		} else {
			hi = mid - 1;
		}
	}
	return candidate;
}

export function lookupBreakpadAddress(
	table: BreakpadTable,
	relAddrHex: string,
): ResolvedNativePosition | null {
	const normalized = normalizeRelAddr(relAddrHex);
	if (!normalized) return null;
	const relAddr = BigInt(normalized);

	const funcIdx = findRightmostIndex(table.funcs, (item) => item.start, relAddr);
	if (funcIdx >= 0 && relAddr < table.funcPrefixMaxEnd[funcIdx]!) {
		for (let j = funcIdx; j >= 0 && table.funcPrefixMaxEnd[j]! > relAddr; j--) {
			const fn = table.funcs[j]!;
			if (relAddr >= fn.start && relAddr < fn.end) {
				const lineIdx = findRightmostIndex(fn.lines, (item) => item.start, relAddr);
				if (lineIdx >= 0 && relAddr < fn.linePrefixMaxEnd[lineIdx]!) {
					for (let k = lineIdx; k >= 0 && fn.linePrefixMaxEnd[k]! > relAddr; k--) {
						const lineEntry = fn.lines[k]!;
						if (relAddr >= lineEntry.start && relAddr < lineEntry.end) {
							const rawFile = table.files.get(lineEntry.fileIndex);
							return {
								fn: scrubText(fn.name, 256),
								file: rawFile ? sanitizeDisplayPath(rawFile) : null,
								line: lineEntry.line,
							};
						}
					}
				}
				return {
					fn: scrubText(fn.name, 256),
					file: null,
					line: null,
				};
			}
		}
	}

	const pubIdx = findRightmostIndex(table.publics, (item) => item.address, relAddr);
	if (pubIdx >= 0) {
		const pub = table.publics[pubIdx]!;
		// Never let an earlier PUBLIC symbol reach past an intervening or enclosing FUNC.
		if (funcIdx < 0 || pub.address >= table.funcPrefixMaxEnd[funcIdx]!) {
			return {
				fn: scrubText(pub.name, 256),
				file: null,
				line: null,
			};
		}
	}
	return null;
}
