import { authenticate, type Issuer } from "./auth";
import { parse, read, Reject } from "./envelope";
import { metricRows, spanRows, type MetricRow, type SpanRow } from "./otlp";
import { errorRow, logRow, type ErrorRow, type LogRow } from "./rows";

interface Sink<T> {
	send(rows: { value: T }[]): Promise<void>;
}

interface Quota {
	limit(options: { key: string }): Promise<{ success: boolean }>;
}

export interface Env {
	ERRORS?: Sink<ErrorRow>;
	LOGS?: Sink<LogRow>;
	METRICS?: Sink<MetricRow>;
	SPANS?: Sink<SpanRow>;
	OTLP_ISSUERS?: readonly Issuer[];
	QUOTA?: Quota;
	PUBLIC_PROJECTS?: readonly unknown[];
	PUBLIC_IP_QUOTA?: Quota;
	PUBLIC_IP_GLOBAL_QUOTA?: Quota;
	PUBLIC_PROJECT_QUOTA?: Quota;
	IP_HASH_SALT?: string;
	CF_WORKER_PROJECTS?: Readonly<Record<string, string>>;
	CF_OTLP_TOKENS?: string;
}

export interface DiagnosticLog {
	surface: "binding" | "public";
	signal: "envelope" | "metrics" | "traces" | "status" | "unknown";
	project: string;
	status: number;
	reason: string;
	rows: number;
	dropped: number;
	duration_ms: number;
}

// Emits a structured PII-free diagnostic log. Every 401/403 rejection always
// records project: "unknown" so untrusted caller identities never leak.
function emitDiagnostic(entry: DiagnosticLog): void {
	const record: DiagnosticLog = {
		surface: entry.surface,
		signal: entry.signal,
		project: entry.status === 401 || entry.status === 403 ? "unknown" : entry.project,
		status: entry.status,
		reason: entry.reason,
		rows: entry.rows,
		dropped: entry.dropped,
		duration_ms: Math.max(0, Math.round(entry.duration_ms)),
	};
	const line = JSON.stringify(record);
	if (record.status >= 500) console.error(line);
	else console.info(line);
}

function hasValidCfOtlpTokens(raw: unknown): boolean {
	if (typeof raw !== "string") return false;
	try {
		const parsed: unknown = JSON.parse(raw);
		return (
			Array.isArray(parsed) &&
			parsed.length >= 1 &&
			parsed.length <= 2 &&
			parsed.every((token) => typeof token === "string" && token.trim().length > 0)
		);
	} catch {
		return false;
	}
}

function isCollectorHealthy(env: Env): boolean {
	if (!env.ERRORS || !env.LOGS || !env.METRICS || !env.SPANS || !env.QUOTA) return false;
	if (env.PUBLIC_PROJECTS !== undefined) {
		if (!Array.isArray(env.PUBLIC_PROJECTS)) return false;
		if (env.PUBLIC_PROJECTS.length > 0) {
			if (
				!env.PUBLIC_IP_QUOTA ||
				!env.PUBLIC_IP_GLOBAL_QUOTA ||
				!env.PUBLIC_PROJECT_QUOTA ||
				typeof env.IP_HASH_SALT !== "string" ||
				env.IP_HASH_SALT.trim().length === 0
			) {
				return false;
			}
		}
	}
	if (env.CF_WORKER_PROJECTS !== undefined) {
		if (
			!env.CF_WORKER_PROJECTS ||
			typeof env.CF_WORKER_PROJECTS !== "object" ||
			Array.isArray(env.CF_WORKER_PROJECTS)
		) {
			return false;
		}
		if (Object.keys(env.CF_WORKER_PROJECTS).length > 0) {
			if (!hasValidCfOtlpTokens(env.CF_OTLP_TOKENS)) return false;
		}
	}
	return true;
}

const maxLogs = 200;
const project = /^[a-z0-9][a-z0-9-]{1,62}$/;

function reasonForStatus(status: number): string {
	switch (status) {
		case 200:
		case 202:
			return "ok";
		case 400:
			return "bad_request";
		case 401:
			return "unauthorized";
		case 403:
			return "forbidden";
		case 404:
			return "not_found";
		case 405:
			return "method_not_allowed";
		case 413:
			return "payload_too_large";
		case 415:
			return "unsupported_media";
		case 422:
			return "unprocessable";
		case 429:
			return "rate_limited";
		case 503:
			return "unavailable";
		default:
			return status >= 500 ? "internal_error" : "rejected";
	}
}

// The Worker's identity is the `props` on its service binding, set in its own
// wrangler config. Any Worker in the account can claim any name there. That is
// accepted: the binding is private and the name is only a label.
export async function ingest(request: Request, env: Env, name: unknown) {
	const startedAt = Date.now();
	const label = typeof name === "string" && project.test(name) ? name : "unknown";
	function reply(status: number, reason = reasonForStatus(status), rows = 0, dropped = 0) {
		emitDiagnostic({
			surface: "binding",
			signal: "envelope",
			project: label,
			status,
			reason,
			rows,
			dropped,
			duration_ms: Date.now() - startedAt,
		});
		return new Response(null, {
			status,
			headers: status === 429 || status === 503 ? { "retry-after": "60" } : {},
		});
	}
	try {
		if (label === "unknown") return reply(403, "invalid_project");
		if (request.method !== "POST") return reply(405);
		if (!/^\/api\/1\/envelope\/?$/.test(new URL(request.url).pathname)) return reply(404);
		if ((request.headers.get("content-encoding") ?? "identity") !== "identity")
			return reply(415);
		if (!env.ERRORS || !env.LOGS || !env.QUOTA) return reply(503, "missing_binding");
		if (!(await env.QUOTA.limit({ key: label })).success) return reply(429);
		let parsed;
		try {
			parsed = parse(await read(request));
		} catch (e) {
			return e instanceof Reject ? reply(e.status, reasonForStatus(e.status), 0, e.dropped) : reply(400);
		}
		const received = Date.now();
		const errors: { value: ErrorRow }[] = [];
		for (const event of parsed.events) {
			const row = await errorRow(event, label, received);
			if (row) errors.push({ value: row });
		}
		const first = errors[0]?.value;
		const logs: { value: LogRow }[] = [];
		for (const item of parsed.logs.slice(0, maxLogs)) {
			const row = await logRow(item, label, received, first);
			if (row) logs.push({ value: row });
		}
		if (!errors.length && !logs.length) return reply(422, "unprocessable", 0, parsed.dropped);
		await Promise.all([
			errors.length ? env.ERRORS.send(errors) : undefined,
			logs.length ? env.LOGS.send(logs) : undefined,
		]);
		return reply(
			202,
			"ok",
			errors.length + logs.length,
			parsed.dropped + Math.max(0, parsed.logs.length - maxLogs),
		);
	} catch {
		return reply(503, "internal_error");
	}
}

// OpenTelemetry batches are larger than one Worker's envelope.
const maxOtlp = 4 * 1024 * 1024;
// A stream takes 5 MB a request.
const maxSend = 1024 * 1024;

async function sendAll<T>(sink: Sink<T>, rows: T[]) {
	let batch: { value: T }[] = [];
	let size = 0;
	for (const value of rows) {
		const length = JSON.stringify(value).length;
		if (batch.length && size + length > maxSend) {
			await sink.send(batch);
			batch = [];
			size = 0;
		}
		batch.push({ value });
		size += length;
	}
	if (batch.length) await sink.send(batch);
}

// OTLP/HTTP with JSON bodies, from services outside Cloudflare, plus the
// unauthenticated /status readiness probe. Nothing is read before auth.
export async function ingestOtlp(request: Request, env: Env, now = Date.now()) {
	const startedAt = Date.now();
	const path = new URL(request.url).pathname;
	if (path === "/status") {
		if (request.method !== "GET") {
			emitDiagnostic({
				surface: "public",
				signal: "status",
				project: "unknown",
				status: 405,
				reason: "method_not_allowed",
				rows: 0,
				dropped: 0,
				duration_ms: Date.now() - startedAt,
			});
			return new Response(null, { status: 405, headers: { "cache-control": "no-store" } });
		}
		const healthy = isCollectorHealthy(env);
		const status = healthy ? 200 : 503;
		emitDiagnostic({
			surface: "public",
			signal: "status",
			project: "unknown",
			status,
			reason: healthy ? "ok" : "degraded",
			rows: 0,
			dropped: 0,
			duration_ms: Date.now() - startedAt,
		});
		return new Response(JSON.stringify({ status: healthy ? "ok" : "degraded" }), {
			status,
			headers: {
				"content-type": "application/json",
				"cache-control": "no-store",
				...(healthy ? {} : { "retry-after": "60" }),
			},
		});
	}
	const signal: DiagnosticLog["signal"] =
		path === "/v1/metrics" ? "metrics" : path === "/v1/traces" ? "traces" : "unknown";
	let label = "unknown";
	function reply(status: number, reason = reasonForStatus(status), rows = 0, dropped = 0) {
		emitDiagnostic({
			surface: "public",
			signal,
			project: label,
			status,
			reason,
			rows,
			dropped,
			duration_ms: Date.now() - startedAt,
		});
		return new Response(status === 200 ? "{}" : null, {
			status,
			headers: {
				...(status === 200 ? { "content-type": "application/json" } : {}),
				...(status === 429 || status === 503 ? { "retry-after": "60" } : {}),
			},
		});
	}
	if (path !== "/v1/metrics" && path !== "/v1/traces") return reply(404);
	if (request.method !== "POST") return reply(405);
	try {
		const project = await authenticate(request, env.OTLP_ISSUERS ?? []);
		if (!project) return reply(401, "unauthorized");
		label = project;
		if (!/^application\/json\b/.test(request.headers.get("content-type") ?? "")) return reply(415);
		const encoding = request.headers.get("content-encoding") ?? "identity";
		if (encoding !== "identity" && encoding !== "gzip") return reply(415);
		if (!env.METRICS || !env.SPANS || !env.QUOTA) return reply(503, "missing_binding");
		if (!(await env.QUOTA.limit({ key: `otlp:${label}` })).success) return reply(429);
		let body: unknown;
		try {
			body = JSON.parse(new TextDecoder().decode(await read(request, maxOtlp, encoding === "gzip")));
		} catch (e) {
			return reply(e instanceof Reject ? e.status : 400);
		}
		if (path === "/v1/metrics") {
			const { rows, dropped } = await metricRows(body, label, now);
			await sendAll(env.METRICS, rows);
			return reply(200, "ok", rows.length, dropped);
		}
		const { rows, dropped } = spanRows(body, label, now);
		await sendAll(env.SPANS, rows);
		return reply(200, "ok", rows.length, dropped);
	} catch {
		return reply(503, "internal_error");
	}
}
