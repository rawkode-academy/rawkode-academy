import { authenticate, type Issuer } from "./auth";
import { parse, read, Reject } from "./envelope";
import { metricRows, spanRows, type MetricRow, type SpanRow } from "./otlp";
import { errorRow, logRow, type ErrorRow, type LogRow } from "./rows";

interface Sink<T> {
	send(rows: { value: T }[]): Promise<void>;
}

export interface Env {
	ERRORS?: Sink<ErrorRow>;
	LOGS?: Sink<LogRow>;
	METRICS?: Sink<MetricRow>;
	SPANS?: Sink<SpanRow>;
	OTLP_ISSUERS?: readonly Issuer[];
	QUOTA?: { limit(options: { key: string }): Promise<{ success: boolean }> };
}

const maxLogs = 200;
const project = /^[a-z0-9][a-z0-9-]{1,62}$/;

// The Worker's identity is the `props` on its service binding, set in its own
// wrangler config. Any Worker in the account can claim any name there. That is
// accepted: the binding is private and the name is only a label.
export async function ingest(request: Request, env: Env, name: unknown) {
	const label = typeof name === "string" && project.test(name) ? name : "unknown";
	function reply(status: number, dropped = 0) {
		console.info({ project: label, status, dropped });
		return new Response(null, {
			status,
			headers: status === 429 ? { "retry-after": "60" } : {},
		});
	}
	try {
		if (label === "unknown") return reply(403);
		if (request.method !== "POST") return reply(405);
		if (!/^\/api\/1\/envelope\/?$/.test(new URL(request.url).pathname)) return reply(404);
		if ((request.headers.get("content-encoding") ?? "identity") !== "identity")
			return reply(415);
		if (!env.ERRORS || !env.LOGS || !env.QUOTA) return reply(503);
		if (!(await env.QUOTA.limit({ key: label })).success) return reply(429);
		let parsed;
		try {
			parsed = parse(await read(request));
		} catch (e) {
			return e instanceof Reject ? reply(e.status, e.dropped) : reply(400);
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
		if (!errors.length && !logs.length) return reply(422, parsed.dropped);
		await Promise.all([
			errors.length ? env.ERRORS.send(errors) : undefined,
			logs.length ? env.LOGS.send(logs) : undefined,
		]);
		return reply(202, parsed.dropped + Math.max(0, parsed.logs.length - maxLogs));
	} catch {
		return reply(503);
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

// OTLP/HTTP with JSON bodies, from services outside Cloudflare. This is the
// only public way in: nothing is read before the token has been checked.
export async function ingestOtlp(request: Request, env: Env, now = Date.now()) {
	let label = "unknown";
	function reply(status: number, rows = 0, dropped = 0) {
		console.info({ project: label, otlp: true, status, rows, dropped });
		return new Response(status === 200 ? "{}" : null, {
			status,
			headers: {
				...(status === 200 ? { "content-type": "application/json" } : {}),
				...(status === 429 || status === 503 ? { "retry-after": "60" } : {}),
			},
		});
	}
	const path = new URL(request.url).pathname;
	if (path !== "/v1/metrics" && path !== "/v1/traces") return new Response(null, { status: 404 });
	if (request.method !== "POST") return reply(405);
	try {
		const project = await authenticate(request, env.OTLP_ISSUERS ?? []);
		if (!project) return reply(401);
		label = project;
		if (!/^application\/json\b/.test(request.headers.get("content-type") ?? "")) return reply(415);
		const encoding = request.headers.get("content-encoding") ?? "identity";
		if (encoding !== "identity" && encoding !== "gzip") return reply(415);
		if (!env.METRICS || !env.SPANS || !env.QUOTA) return reply(503);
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
			return reply(200, rows.length, dropped);
		}
		const { rows, dropped } = spanRows(body, label, now);
		await sendAll(env.SPANS, rows);
		return reply(200, rows.length, dropped);
	} catch {
		return reply(503);
	}
}
