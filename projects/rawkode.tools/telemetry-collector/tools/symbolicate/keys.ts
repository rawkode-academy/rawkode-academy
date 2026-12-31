import { normalizeDebugId } from "@rawkodeacademy/worker-telemetry/scrub";

export type SymbolKind = "js" | "native";

export interface ValidatedSymbolKey {
	ok: true;
	kind: SymbolKind;
	project: string;
	release: string;
	debug_id: string;
	key: string;
}

export interface InvalidSymbolKey {
	ok: false;
	reason: string;
}

const projectPattern = /^[a-z0-9][a-z0-9-]{1,62}$/;
const releasePattern = /^[A-Za-z0-9][A-Za-z0-9._@+-]{0,63}$/;
const relAddrPattern = /^0x[0-9a-f]{1,16}$/i;
const controlOrWhitespace = /[\x00-\x20\x7f]/;

function hasForbiddenSegmentChars(value: string): boolean {
	return (
		value.includes("..") ||
		value.includes("/") ||
		value.includes("\\") ||
		value.includes("%") ||
		controlOrWhitespace.test(value)
	);
}

export function normalizeRelAddr(value: unknown): string | undefined {
	if (typeof value !== "string" || !relAddrPattern.test(value)) return undefined;
	return value.toLowerCase();
}

export function buildSymbolKey(parts: {
	kind: unknown;
	project: unknown;
	release: unknown;
	debug_id: unknown;
}): ValidatedSymbolKey | InvalidSymbolKey {
	if (parts.kind !== "js" && parts.kind !== "native") {
		return { ok: false, reason: "invalid_kind" };
	}
	if (
		typeof parts.project !== "string" ||
		hasForbiddenSegmentChars(parts.project) ||
		!projectPattern.test(parts.project)
	) {
		return { ok: false, reason: "invalid_project" };
	}
	if (
		typeof parts.release !== "string" ||
		hasForbiddenSegmentChars(parts.release) ||
		!releasePattern.test(parts.release)
	) {
		return { ok: false, reason: "invalid_release" };
	}
	if (typeof parts.debug_id !== "string" || hasForbiddenSegmentChars(parts.debug_id)) {
		return { ok: false, reason: "invalid_debug_id" };
	}
	const debug_id = normalizeDebugId(parts.debug_id);
	if (!debug_id) {
		return { ok: false, reason: "invalid_debug_id" };
	}
	const ext = parts.kind === "js" ? "map.gz" : "sym.gz";
	const key = `${parts.kind}/${parts.project}/${parts.release}/${debug_id}.${ext}`;
	const segments = key.split("/");
	if (
		segments.length !== 4 ||
		key.includes("..") ||
		key.includes("\\") ||
		key.includes("%") ||
		controlOrWhitespace.test(key)
	) {
		return { ok: false, reason: "invalid_key" };
	}
	return {
		ok: true,
		kind: parts.kind,
		project: parts.project,
		release: parts.release,
		debug_id,
		key,
	};
}
