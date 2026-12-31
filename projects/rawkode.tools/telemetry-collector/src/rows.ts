import {
	normalizeDebugId,
	safeAttributes,
	scrubText,
	templatePath,
} from "@rawkodeacademy/worker-telemetry/scrub";

// Rows are rebuilt field by field from an allowlist. Nothing from the envelope
// is copied through, so a field the SDK or a Worker adds is never stored.

const day = 86_400_000;
const hex32 = /^[0-9a-f]{32}$/;
const hex16 = /^[0-9a-f]{16}$/i;
const dashedUuid = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
const hexAddr = /^0x[0-9a-f]{1,16}$/i;
const envPattern = /^[a-z0-9][a-z0-9-]{0,31}$/;
const releasePattern = /^[A-Za-z0-9][A-Za-z0-9._@+-]{0,63}$/;
const servicePattern = /^[a-z0-9][a-z0-9._-]{0,63}$/;
const printableAscii256 = /^[\x20-\x7e]{1,256}$/;
const levels = ["debug", "info", "warning", "error", "fatal"] as const;
const platforms = ["javascript", "rust", "native", "node", "python", "go", "other"] as const;
const logLevels = ["trace", "debug", "info", "warn", "error", "fatal"] as const;
const methods = ["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS"];
const maxFrames = 50;
const maxDebugImages = 512;

export interface ErrorRow {
	event_id: string;
	project: string;
	environment: string;
	release: string;
	platform: string;
	level: string;
	handled: boolean;
	occurred_at: string;
	received_at: string;
	exception_type: string;
	exception_value: string;
	fingerprint: string;
	trace_id: string;
	span_id: string;
	service: string;
	http_status: string;
	method: string;
	url_path: string;
	frames: string;
}

export interface LogRow {
	log_id: string;
	project: string;
	environment: string;
	release: string;
	level: string;
	logged_at: string;
	received_at: string;
	message: string;
	trace_id: string;
	attributes: string;
}

type Obj = Record<string, unknown>;
const obj = (value: unknown): Obj =>
	value && typeof value === "object" && !Array.isArray(value) ? (value as Obj) : {};
const pick = <T extends string>(value: unknown, allowed: readonly T[], fallback: T): T =>
	allowed.find((entry) => entry === value) ?? fallback;
const name = (value: unknown, fallback: string, max = 64) =>
	typeof value === "string" && new RegExp(`^[A-Za-z0-9_$.-]{1,${max}}$`).test(value)
		? value
		: fallback;

const customFingerprintToken = /^[A-Za-z0-9_.:/-]{1,64}$/;
const maxCustomFingerprint = 8;

export interface ErrorRowOptions {
	maxFrames?: number;
	allowCustomFingerprint?: boolean;
}

export function normalizeEventId(value: unknown): string | null {
	if (typeof value !== "string") return null;
	let lower: string;
	if (dashedUuid.test(value)) lower = value.toLowerCase().replace(/-/g, "");
	else if (/^[0-9a-f]{32}$/i.test(value)) lower = value.toLowerCase();
	else return null;
	return /^0+$/.test(lower) ? null : lower;
}

function normalizeTraceId(value: unknown): string {
	return normalizeEventId(value) ?? "";
}

function normalizeSpanId(value: unknown): string {
	if (typeof value !== "string" || !hex16.test(value)) return "";
	const lower = value.toLowerCase();
	return /^0+$/.test(lower) ? "" : lower;
}

export function normalizeRelease(value: unknown, fallback = "unknown"): string {
	if (typeof value !== "string") return fallback;
	return releasePattern.test(value) && !value.includes("..") ? value : fallback;
}

function normalizeEnvironment(value: unknown, fallback = "unknown"): string {
	return typeof value === "string" && envPattern.test(value) ? value : fallback;
}

function normalizeService(value: unknown): string {
	return typeof value === "string" && servicePattern.test(value) ? value : "";
}

function normalizeHttpStatus(value: unknown): string {
	return typeof value === "number" && Number.isInteger(value) && value >= 100 && value <= 599
		? String(value)
		: "";
}

function frameFn(value: unknown): string {
	return typeof value === "string" && printableAscii256.test(value) ? scrubText(value, 256) : "";
}

interface NativeImage {
	start: bigint;
	end: bigint;
	debug_id: string;
}

function parseDebugImages(event: Obj): {
	nativeImages: NativeImage[];
	jsImages: Map<string, string>;
} {
	const nativeImages: NativeImage[] = [];
	const jsImages = new Map<string, string>();
	const rawImages = obj(event.debug_meta).images;
	if (!Array.isArray(rawImages)) return { nativeImages, jsImages };
	for (const rawImg of rawImages.slice(0, maxDebugImages)) {
		const img = obj(rawImg);
		const debug_id = normalizeDebugId(img.debug_id);
		if (!debug_id) continue;
		if (typeof img.image_addr === "string" && hexAddr.test(img.image_addr)) {
			let size: bigint | null = null;
			if (typeof img.image_size === "number" && Number.isSafeInteger(img.image_size) && img.image_size > 0) {
				size = BigInt(img.image_size);
			} else if (typeof img.image_size === "string" && hexAddr.test(img.image_size)) {
				const parsed = BigInt(img.image_size);
				if (parsed > 0n) size = parsed;
			}
			if (size !== null) {
				const start = BigInt(img.image_addr);
				nativeImages.push({ start, end: start + size, debug_id });
			}
		} else if (typeof img.code_file === "string" && img.code_file.length > 0) {
			jsImages.set(img.code_file, debug_id);
		}
	}
	return { nativeImages, jsImages };
}

export async function digest(text: string) {
	const hash = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text));
	return [...new Uint8Array(hash)]
		.map((b) => b.toString(16).padStart(2, "0"))
		.join("")
		.slice(0, 32);
}

// Seconds (Sentry) to a Date inside [now - 1 day, now + 5 minutes]. Anything
// else is stamped with the receive time.
function instant(seconds: unknown, received: number) {
	const ms = typeof seconds === "number" ? seconds * 1000 : NaN;
	return new Date(Number.isFinite(ms) && ms > received - day && ms < received + 300_000 ? ms : received);
}

export async function errorRow(
	event: Obj,
	project: string,
	received: number,
	options: ErrorRowOptions = {},
): Promise<ErrorRow | null> {
	const event_id = normalizeEventId(event.event_id);
	if (!event_id || !hex32.test(event_id)) return null;
	const values = obj(event.exception).values;
	const entry = Array.isArray(values) ? obj(values[values.length - 1]) : {};
	const message = typeof event.message === "string" ? event.message : obj(event.logentry).formatted;
	if (!Object.keys(entry).length && typeof message !== "string") return null;
	const frameLimit = options.maxFrames ?? maxFrames;
	const { nativeImages, jsImages } = parseDebugImages(event);
	const rawFrames = obj(entry.stacktrace).frames;
	const frames = (Array.isArray(rawFrames) ? rawFrames : []).slice(-frameLimit).map((raw) => {
		const frame = obj(raw);
		let debug_id: string | undefined;
		let rel_addr: string | undefined;
		if (typeof frame.instruction_addr === "string" && hexAddr.test(frame.instruction_addr)) {
			const instr = BigInt(frame.instruction_addr);
			const matched = nativeImages.find((img) => instr >= img.start && instr < img.end);
			if (matched) {
				debug_id = matched.debug_id;
				rel_addr = `0x${(instr - matched.start).toString(16)}`;
			}
		}
		if (!debug_id) {
			debug_id =
				(typeof frame.abs_path === "string" ? jsImages.get(frame.abs_path) : undefined) ??
				(typeof frame.filename === "string" ? jsImages.get(frame.filename) : undefined) ??
				normalizeDebugId(frame.debug_id);
		}
		return {
			file: templatePath(frame.filename ?? frame.abs_path, 200),
			fn: frameFn(frame.function),
			line: Number.isSafeInteger(frame.lineno) ? frame.lineno : null,
			col: Number.isSafeInteger(frame.colno) ? frame.colno : null,
			in_app: frame.in_app === true,
			...(debug_id ? { debug_id } : {}),
			...(rel_addr ? { rel_addr } : {}),
		};
	});
	const exception_type = entry.type === undefined ? "Message" : name(entry.type, "Error");
	const exception_value = scrubText(entry.value ?? message, 1024);
	// Grouping: authenticated senders may supply 1-8 validated custom tokens;
	// empty [] or invalid arrays fall back to derived grouping. Public callers
	// never control grouping.
	let fingerprintSource: string;
	if (
		options.allowCustomFingerprint !== false &&
		Array.isArray(event.fingerprint) &&
		event.fingerprint.length >= 1 &&
		event.fingerprint.length <= maxCustomFingerprint &&
		event.fingerprint.every((token) => typeof token === "string" && customFingerprintToken.test(token))
	) {
		fingerprintSource = `${project}|custom|${event.fingerprint.join("|")}`;
	} else {
		const top = frames.filter((f) => f.in_app).slice(-3);
		const key = (top.length ? top : frames.slice(-3)).map((f) => f.fn).join("|");
		fingerprintSource = `${project}|${exception_type}|${exception_value.replace(/[0-9a-f]*\d[0-9a-f]*/gi, "#")}|${key}`;
	}
	const request = obj(event.request);
	const method = typeof request.method === "string" ? request.method.toUpperCase() : "";
	const contexts = obj(event.contexts);
	const trace = obj(contexts.trace);
	return {
		event_id,
		project,
		environment: normalizeEnvironment(event.environment),
		release: normalizeRelease(event.release),
		platform: pick(event.platform, platforms, "other"),
		level: pick(event.level, levels, "error"),
		handled: obj(entry.mechanism).handled === true,
		occurred_at: instant(event.timestamp, received).toISOString(),
		received_at: new Date(received).toISOString(),
		exception_type,
		exception_value,
		fingerprint: await digest(fingerprintSource),
		trace_id: normalizeTraceId(trace.trace_id),
		span_id: normalizeSpanId(trace.span_id),
		service: normalizeService(obj(contexts.service).name),
		http_status: normalizeHttpStatus(obj(contexts.response).status_code),
		method: methods.includes(method) ? method : "",
		url_path: templatePath(request.url),
		frames: JSON.stringify(frames),
	};
}

export async function logRow(
	raw: Obj,
	project: string,
	received: number,
	fallback?: { release: string; environment: string },
): Promise<LogRow | null> {
	if (typeof raw.body !== "string") return null;
	const rawAttributes = obj(raw.attributes);
	const unwrap = (entry: unknown) =>
		entry && typeof entry === "object" && !Array.isArray(entry) && "value" in entry
			? (entry as { value: unknown }).value
			: entry;
	const { release: rawRelease, environment: rawEnvironment, ...restAttributes } = rawAttributes;
	const attributes = safeAttributes(restAttributes);
	const release = normalizeRelease(unwrap(rawRelease), fallback?.release ?? "unknown");
	const environment = normalizeEnvironment(
		unwrap(rawEnvironment),
		fallback?.environment ?? "unknown",
	);
	const at = instant(raw.timestamp, received);
	const level = pick(raw.level, logLevels, "info");
	const message = scrubText(raw.body, 2048);
	return {
		log_id: await digest(`${project}|${release}|${at.getTime()}|${level}|${raw.body}`),
		project,
		environment,
		release,
		level,
		logged_at: at.toISOString(),
		received_at: new Date(received).toISOString(),
		message,
		trace_id: normalizeTraceId(raw.trace_id),
		attributes: JSON.stringify(attributes),
	};
}
