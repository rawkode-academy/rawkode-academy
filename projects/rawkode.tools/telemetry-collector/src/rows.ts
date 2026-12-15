import { safeAttributes, scrubText, templatePath } from "@rawkodeacademy/worker-telemetry/scrub";

// Rows are rebuilt field by field from an allowlist. Nothing from the envelope
// is copied through, so a field the SDK or a Worker adds is never stored.

const day = 86_400_000;
const hex32 = /^[0-9a-f]{32}$/;
const levels = ["debug", "info", "warning", "error", "fatal"] as const;
const logLevels = ["trace", "debug", "info", "warn", "error", "fatal"] as const;
const methods = ["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS"];
const maxFrames = 50;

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
): Promise<ErrorRow | null> {
	const event_id = event.event_id;
	if (typeof event_id !== "string" || !hex32.test(event_id)) return null;
	const values = obj(event.exception).values;
	const entry = Array.isArray(values) ? obj(values[values.length - 1]) : {};
	const message = typeof event.message === "string" ? event.message : obj(event.logentry).formatted;
	if (!Object.keys(entry).length && typeof message !== "string") return null;
	const rawFrames = obj(entry.stacktrace).frames;
	const frames = (Array.isArray(rawFrames) ? rawFrames : []).slice(-maxFrames).map((raw) => {
		const frame = obj(raw);
		return {
			file: templatePath(frame.filename ?? frame.abs_path, 200),
			fn: name(frame.function, "", 128),
			line: Number.isSafeInteger(frame.lineno) ? frame.lineno : null,
			col: Number.isSafeInteger(frame.colno) ? frame.colno : null,
			in_app: frame.in_app === true,
		};
	});
	const exception_type = entry.type === undefined ? "Message" : name(entry.type, "Error");
	const exception_value = scrubText(entry.value ?? message, 1024);
	// Grouping: type, message with its numbers masked, and the names of the top
	// three in-app functions. No line numbers or files, so a deploy does not
	// split a group. Bundled frames are anonymous until source maps resolve
	// them, which makes the message the main discriminator for now.
	const top = frames.filter((f) => f.in_app).slice(-3);
	const key = (top.length ? top : frames.slice(-3)).map((f) => f.fn).join("|");
	const request = obj(event.request);
	const method = String(request.method ?? "").toUpperCase();
	const trace = obj(obj(event.contexts).trace).trace_id;
	return {
		event_id,
		project,
		environment: name(event.environment, "unknown", 32),
		release: name(event.release, "unknown"),
		platform: "javascript",
		level: pick(event.level, levels, "error"),
		handled: obj(entry.mechanism).handled === true,
		occurred_at: instant(event.timestamp, received).toISOString(),
		received_at: new Date(received).toISOString(),
		exception_type,
		exception_value,
		fingerprint: await digest(
			`${project}|${exception_type}|${exception_value.replace(/[0-9a-f]*\d[0-9a-f]*/gi, "#")}|${key}`,
		),
		trace_id: typeof trace === "string" && hex32.test(trace) ? trace : "",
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
	const attributes = safeAttributes(raw.attributes);
	const release = name(attributes.release, fallback?.release ?? "unknown");
	const environment = name(attributes.environment, fallback?.environment ?? "unknown", 32);
	delete attributes.release;
	delete attributes.environment;
	const at = instant(raw.timestamp, received);
	const level = pick(raw.level, logLevels, "info");
	const message = scrubText(raw.body, 2048);
	const trace = raw.trace_id;
	return {
		log_id: await digest(`${project}|${release}|${at.getTime()}|${level}|${raw.body}`),
		project,
		environment,
		release,
		level,
		logged_at: at.toISOString(),
		received_at: new Date(received).toISOString(),
		message,
		trace_id: typeof trace === "string" && hex32.test(trace) ? trace : "",
		attributes: JSON.stringify(attributes),
	};
}
