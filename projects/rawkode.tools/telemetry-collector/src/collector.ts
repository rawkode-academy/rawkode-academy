import {
	authenticateOidc,
	authenticatePublicKey,
	corsOriginForErrorProject,
	corsOriginForTraces,
	parseCfOtlpTokens,
	parseSentryPublicKey,
	validatePublicProjects,
	verifyCfOtlpToken,
	type Issuer,
	type PublicProject,
} from "./auth";
import { limit as envelopeLimit, parse, read, Reject } from "./envelope";
import { cfSpanRows, metricRows, spanRows, type MetricRow, type SpanRow } from "./otlp";
import { decodeOtlpMetricsProto, decodeOtlpTracesProto } from "./otlp-proto";
import { digest, errorRow, logRow, type ErrorRow, type LogRow } from "./rows";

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
	PUBLIC_PROJECTS?: readonly PublicProject[];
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

const maxLogs = 200;
const maxOtlp = 4 * 1024 * 1024;
const maxSend = 1024 * 1024;
const maxOidcErrorDropped = 15;
const maxOidcErrorFrames = 50;
const publicErrorLimit = 64 * 1024;
const maxPublicErrorDropped = 5;
const maxPublicErrorFrames = 30;
const publicTraceCompressedLimit = 128 * 1024;
const publicTraceUnpackedLimit = 256 * 1024;
const maxMetricPoints = 10_000;
const maxOidcSpans = 2_000;
const maxPublicSpans = 64;
const projectPattern = /^[a-z0-9][a-z0-9-]{1,62}$/;
const publicSentryIdPattern = /^(?:[2-9]|[1-9]\d+)$/;
const envelopePathPattern = /^\/api\/([^/]+)\/envelope\/?$/;
const utf8 = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });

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

function isPlainObject(value: unknown): value is Record<string, unknown> {
	return Boolean(value) && typeof value === "object" && !Array.isArray(value);
}

function isCollectorHealthy(env: Env): boolean {
	if (!env.ERRORS || !env.LOGS || !env.METRICS || !env.SPANS || !env.QUOTA) return false;
	const publicProjects = validatePublicProjects(
		env.PUBLIC_PROJECTS,
		env.OTLP_ISSUERS,
		env.CF_WORKER_PROJECTS,
	);
	if (publicProjects === null) return false;
	if (publicProjects.length > 0) {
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
	if (env.CF_WORKER_PROJECTS !== undefined) {
		if (!isPlainObject(env.CF_WORKER_PROJECTS)) return false;
		if (Object.keys(env.CF_WORKER_PROJECTS).length > 0) {
			if (parseCfOtlpTokens(env.CF_OTLP_TOKENS) === null) return false;
		}
	}
	return true;
}

function reasonForStatus(status: number): string {
	switch (status) {
		case 200:
		case 202:
		case 204:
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

function mediaTypeOf(request: Request): string {
	const raw = request.headers.get("content-type");
	if (raw === null) return "";
	return raw.split(";", 1)[0]!.trim().toLowerCase();
}

function isValidSentryContentType(request: Request): boolean {
	const media = mediaTypeOf(request);
	return media === "" || media === "application/x-sentry-envelope" || media === "text/plain";
}

function parseOtlpMediaType(request: Request): "json" | "proto" | null {
	const media = mediaTypeOf(request);
	if (media === "application/json") return "json";
	if (media === "application/x-protobuf") return "proto";
	return null;
}

function parseEncoding(request: Request): "identity" | "gzip" | null {
	const raw = request.headers.get("content-encoding");
	if (raw === null || raw.trim() === "") return "identity";
	const enc = raw.trim().toLowerCase();
	return enc === "identity" || enc === "gzip" ? enc : null;
}

function preflightHeaders(origin: string): Record<string, string> {
	return {
		"access-control-allow-origin": origin,
		vary: "Origin",
		"access-control-allow-methods": "POST, OPTIONS",
		"access-control-allow-headers":
			"Content-Type, Content-Encoding, X-Telemetry-Key, X-Sentry-Auth",
		"access-control-max-age": "600",
	};
}

function corsHeaders(origin: string | undefined): Record<string, string> {
	return origin ? { "access-control-allow-origin": origin, vary: "Origin" } : {};
}

function parseJsonObject(bytes: Uint8Array): Record<string, unknown> {
	let parsed: unknown;
	try {
		parsed = JSON.parse(utf8.decode(bytes));
	} catch {
		throw new Reject(400);
	}
	if (!isPlainObject(parsed)) throw new Reject(400);
	return parsed;
}

function hasPublicBindings(env: Env): boolean {
	return Boolean(
		env.PUBLIC_IP_QUOTA &&
			env.PUBLIC_IP_GLOBAL_QUOTA &&
			env.PUBLIC_PROJECT_QUOTA &&
			typeof env.IP_HASH_SALT === "string" &&
			env.IP_HASH_SALT.trim().length > 0,
	);
}

async function checkPublicQuotas(
	env: Env,
	clientIp: string,
	label: string,
	signal: "errors" | "traces",
): Promise<boolean> {
	const ipHash = await digest(`${env.IP_HASH_SALT!}:${clientIp}`);
	const global = await env.PUBLIC_IP_GLOBAL_QUOTA!.limit({ key: `ipg:${ipHash}` });
	if (!global.success) return false;
	const perIp = await env.PUBLIC_IP_QUOTA!.limit({ key: `ip:${ipHash}:${label}:${signal}` });
	if (!perIp.success) return false;
	const perProject = await env.PUBLIC_PROJECT_QUOTA!.limit({ key: `pub:${label}:${signal}` });
	return perProject.success;
}

// The Worker's identity is the `props` on its service binding, set in its own
// wrangler config. Any Worker in the account can claim any name there. That is
// accepted: the binding is private and the name is only a label.
export async function ingest(request: Request, env: Env, name: unknown) {
	const startedAt = Date.now();
	const label = typeof name === "string" && projectPattern.test(name) ? name : "unknown";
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

// Public handler for telemetry.rawkode.tools: OIDC error envelopes, public-key
// error envelopes and traces, OIDC OTLP JSON/protobuf metrics and traces,
// two-phase Cloudflare native OTLP traces, and unauthenticated GET /status.
export async function ingestOtlp(request: Request, env: Env, now = Date.now()) {
	const startedAt = Date.now();
	const url = new URL(request.url);
	const path = url.pathname;
	const origin = request.headers.get("origin");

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

	const envelopeMatch = envelopePathPattern.exec(path);
	const signal: DiagnosticLog["signal"] = envelopeMatch
		? "envelope"
		: path === "/v1/metrics"
			? "metrics"
			: path === "/v1/traces"
				? "traces"
				: "unknown";
	let label = "unknown";
	let allowedCorsOrigin: string | undefined;

	function reply(
		status: number,
		reason = reasonForStatus(status),
		rows = 0,
		dropped = 0,
		options: { body?: BodyInit | null; contentType?: string; headers?: Record<string, string> } = {},
	) {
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
		return new Response(options.body ?? null, {
			status,
			headers: {
				...(options.contentType ? { "content-type": options.contentType } : {}),
				...(status === 429 || status === 503 ? { "retry-after": "60" } : {}),
				...corsHeaders(allowedCorsOrigin),
				...options.headers,
			},
		});
	}

	try {
		if (envelopeMatch) {
			const sentryId = envelopeMatch[1]!;
			if (sentryId === "1") {
				// OIDC external error intake (e.g. tartan-errors).
				if (request.method !== "POST") return reply(405);
				const hasPubSentry =
					request.headers.has("x-sentry-auth") || url.searchParams.has("sentry_key");
				if (hasPubSentry) return reply(401, "conflicting_auth");
				const auth = await authenticateOidc(request, env.OTLP_ISSUERS ?? [], "errors");
				if (!auth.ok) return reply(auth.status, auth.reason);
				label = auth.project;
				if (!isValidSentryContentType(request)) return reply(415);
				const encoding = parseEncoding(request);
				if (!encoding) return reply(415);
				if (!env.ERRORS || !env.QUOTA) return reply(503, "missing_binding");
				if (!(await env.QUOTA.limit({ key: `oidc-errors:${label}` })).success) return reply(429);
				let parsed;
				try {
					const bytes = await read(request, envelopeLimit, encoding === "gzip", envelopeLimit);
					parsed = parse(bytes, { allowLogs: false, maxDropped: maxOidcErrorDropped });
				} catch (e) {
					return e instanceof Reject
						? reply(e.status, reasonForStatus(e.status), 0, e.dropped)
						: reply(400);
				}
				const errors: { value: ErrorRow }[] = [];
				for (const event of parsed.events) {
					const row = await errorRow(event, label, now, {
						maxFrames: maxOidcErrorFrames,
						allowCustomFingerprint: true,
					});
					if (row) errors.push({ value: row });
				}
				if (!errors.length) return reply(422, "unprocessable", 0, parsed.dropped);
				await env.ERRORS.send(errors);
				return reply(202, "ok", errors.length, parsed.dropped, {
					body: JSON.stringify({ id: errors[0]!.value.event_id }),
					contentType: "application/json",
				});
			}

			if (!publicSentryIdPattern.test(sentryId)) return reply(404);

			// Public-key error intake (:id >= 2).
			const publicProjects = validatePublicProjects(
				env.PUBLIC_PROJECTS,
				env.OTLP_ISSUERS,
				env.CF_WORKER_PROJECTS,
			);
			if (request.method === "OPTIONS") {
				if (publicProjects === null) return reply(503, "invalid_config");
				const matchedOrigin = corsOriginForErrorProject(origin, publicProjects, sentryId);
				if (!matchedOrigin) return reply(403, "origin_forbidden");
				return reply(204, "ok", 0, 0, { headers: preflightHeaders(matchedOrigin) });
			}
			if (request.method !== "POST") return reply(405);
			if (publicProjects === null) return reply(503, "invalid_config");
			allowedCorsOrigin = corsOriginForErrorProject(origin, publicProjects, sentryId);
			if (request.headers.has("authorization")) return reply(401, "conflicting_auth");
			const parsedKey = parseSentryPublicKey(request);
			if (parsedKey.invalid || !parsedKey.present) return reply(401, "unauthorized");
			const auth = authenticatePublicKey(parsedKey.key, publicProjects, "errors", sentryId);
			if (!auth.ok) return reply(auth.status, auth.reason);
			label = auth.entry.project;
			if (origin !== null && (!auth.entry.allow_browser || !auth.entry.origins.includes(origin))) {
				allowedCorsOrigin = undefined;
				return reply(403, "origin_forbidden");
			}
			if (!env.ERRORS || !hasPublicBindings(env)) return reply(503, "missing_binding");
			const clientIp = request.headers.get("cf-connecting-ip")?.trim() ?? "";
			if (!clientIp) return reply(403, "missing_client_ip");
			if (!(await checkPublicQuotas(env, clientIp, label, "errors"))) return reply(429);
			if (!isValidSentryContentType(request)) return reply(415);
			const encoding = parseEncoding(request);
			if (!encoding) return reply(415);
			let parsed;
			try {
				const bytes = await read(
					request,
					publicErrorLimit,
					encoding === "gzip",
					publicErrorLimit,
				);
				parsed = parse(bytes, { allowLogs: false, maxDropped: maxPublicErrorDropped });
			} catch (e) {
				return e instanceof Reject
					? reply(e.status, reasonForStatus(e.status), 0, e.dropped)
					: reply(400);
			}
			const errors: { value: ErrorRow }[] = [];
			for (const event of parsed.events) {
				const row = await errorRow(event, label, now, {
					maxFrames: maxPublicErrorFrames,
					allowCustomFingerprint: false,
				});
				if (row) errors.push({ value: row });
			}
			if (!errors.length) return reply(422, "unprocessable", 0, parsed.dropped);
			await env.ERRORS.send(errors);
			return reply(202, "ok", errors.length, parsed.dropped, {
				body: JSON.stringify({ id: errors[0]!.value.event_id }),
				contentType: "application/json",
			});
		}

		if (path === "/v1/traces") {
			if (request.method === "OPTIONS") {
				const publicProjects = validatePublicProjects(
					env.PUBLIC_PROJECTS,
					env.OTLP_ISSUERS,
					env.CF_WORKER_PROJECTS,
				);
				if (publicProjects === null) return reply(503, "invalid_config");
				const matchedOrigin = corsOriginForTraces(origin, publicProjects);
				if (!matchedOrigin) return reply(403, "origin_forbidden");
				return reply(204, "ok", 0, 0, { headers: preflightHeaders(matchedOrigin) });
			}
			if (request.method !== "POST") return reply(405);

			const hasAuth = request.headers.has("authorization");
			const hasCfToken = request.headers.has("x-cf-telemetry-token");
			const hasPubKey = request.headers.has("x-telemetry-key");
			const authCount = Number(hasAuth) + Number(hasCfToken) + Number(hasPubKey);
			if (authCount !== 1) {
				if (origin !== null) {
					const validPublicProjects = validatePublicProjects(
						env.PUBLIC_PROJECTS,
						env.OTLP_ISSUERS,
						env.CF_WORKER_PROJECTS,
					);
					if (validPublicProjects !== null) {
						allowedCorsOrigin = corsOriginForTraces(origin, validPublicProjects);
					}
				}
				return reply(401, authCount > 1 ? "conflicting_auth" : "unauthorized");
			}

			if (hasAuth) {
				const auth = await authenticateOidc(request, env.OTLP_ISSUERS ?? [], "traces");
				if (!auth.ok) return reply(auth.status, auth.reason);
				label = auth.project;
				const media = parseOtlpMediaType(request);
				if (!media) return reply(415);
				const encoding = parseEncoding(request);
				if (!encoding) return reply(415);
				if (!env.SPANS || !env.QUOTA) return reply(503, "missing_binding");
				if (!(await env.QUOTA.limit({ key: `otlp:${label}` })).success) return reply(429);
				let rows: SpanRow[];
				let dropped: number;
				try {
					const bytes = await read(request, maxOtlp, encoding === "gzip", maxOtlp);
					const body =
						media === "proto"
							? decodeOtlpTracesProto(bytes, maxOidcSpans)
							: parseJsonObject(bytes);
					const result = spanRows(body, label, now, { mode: "oidc", maxSpans: maxOidcSpans });
					rows = result.rows;
					dropped = result.dropped;
				} catch (e) {
					return e instanceof Reject
						? reply(e.status, reasonForStatus(e.status), 0, e.dropped)
						: reply(400);
				}
				await sendAll(env.SPANS, rows);
				return reply(200, "ok", rows.length, dropped, {
					body: media === "proto" ? new Uint8Array(0) : "{}",
					contentType: media === "proto" ? "application/x-protobuf" : "application/json",
				});
			}

			if (hasCfToken) {
				if (env.CF_WORKER_PROJECTS !== undefined && !isPlainObject(env.CF_WORKER_PROJECTS)) {
					return reply(503, "invalid_config");
				}
				const workerProjects = env.CF_WORKER_PROJECTS ?? {};
				const tokens = parseCfOtlpTokens(env.CF_OTLP_TOKENS);
				if (!tokens) {
					if (Object.keys(workerProjects).length > 0 || env.CF_OTLP_TOKENS !== undefined) {
						return reply(503, "invalid_config");
					}
					return reply(401, "unauthorized");
				}
				const candidate = request.headers.get("x-cf-telemetry-token") ?? "";
				if (!(await verifyCfOtlpToken(candidate, tokens))) return reply(401, "unauthorized");
				if (parseOtlpMediaType(request) !== "json") return reply(415);
				const encoding = parseEncoding(request);
				if (!encoding) return reply(415);
				if (!env.SPANS || !env.QUOTA) return reply(503, "missing_binding");
				if (!(await env.QUOTA.limit({ key: "cf-otlp:ingest" })).success) return reply(429);
				let body: Record<string, unknown>;
				try {
					const bytes = await read(request, maxOtlp, encoding === "gzip", maxOtlp);
					body = parseJsonObject(bytes);
					if (body.resourceSpans !== undefined) {
						if (!Array.isArray(body.resourceSpans)) throw new Reject(400);
					} else if (Object.keys(body).length > 0) {
						throw new Reject(400);
					}
				} catch (e) {
					return e instanceof Reject
						? reply(e.status, reasonForStatus(e.status), 0, e.dropped)
						: reply(400);
				}
				if (!body.resourceSpans || (body.resourceSpans as unknown[]).length === 0) {
					label = "cf-otlp";
					return reply(200, "handshake", 0, 0, {
						body: "{}",
						contentType: "application/json",
					});
				}
				let result;
				try {
					result = cfSpanRows(body, workerProjects, now, maxOidcSpans);
				} catch (e) {
					return e instanceof Reject
						? reply(e.status, reasonForStatus(e.status), 0, e.dropped)
						: reply(400);
				}
				if (result.listedWorkers === 0) {
					label = "unknown";
					return reply(200, "unlisted_worker", 0, result.dropped, {
						body: "{}",
						contentType: "application/json",
					});
				}
				await sendAll(env.SPANS, result.rows);
				if (result.unlistedWorkers > 0) {
					emitDiagnostic({
						surface: "public",
						signal: "traces",
						project: "unknown",
						status: 200,
						reason: "unlisted_worker",
						rows: 0,
						dropped: result.unlistedWorkers,
						duration_ms: Date.now() - startedAt,
					});
				}
				label =
					result.matchedProjects.size === 1 ? [...result.matchedProjects][0]! : "cf-otlp";
				return reply(200, "ok", result.rows.length, result.dropped, {
					body: "{}",
					contentType: "application/json",
				});
			}

			// Public-key traces (X-Telemetry-Key).
			const publicProjects = validatePublicProjects(
				env.PUBLIC_PROJECTS,
				env.OTLP_ISSUERS,
				env.CF_WORKER_PROJECTS,
			);
			if (publicProjects === null) return reply(503, "invalid_config");
			allowedCorsOrigin = corsOriginForTraces(origin, publicProjects);
			const auth = authenticatePublicKey(
				request.headers.get("x-telemetry-key"),
				publicProjects,
				"traces",
			);
			if (!auth.ok) return reply(auth.status, auth.reason);
			label = auth.entry.project;
			if (origin !== null && (!auth.entry.allow_browser || !auth.entry.origins.includes(origin))) {
				allowedCorsOrigin = undefined;
				return reply(403, "origin_forbidden");
			}
			if (!env.SPANS || !hasPublicBindings(env)) return reply(503, "missing_binding");
			const clientIp = request.headers.get("cf-connecting-ip")?.trim() ?? "";
			if (!clientIp) return reply(403, "missing_client_ip");
			if (!(await checkPublicQuotas(env, clientIp, label, "traces"))) return reply(429);
			const media = parseOtlpMediaType(request);
			if (!media) return reply(415);
			const encoding = parseEncoding(request);
			if (!encoding) return reply(415);
			let rows: SpanRow[];
			let dropped: number;
			try {
				const bytes = await read(
					request,
					publicTraceUnpackedLimit,
					encoding === "gzip",
					publicTraceCompressedLimit,
				);
				const body =
					media === "proto"
						? decodeOtlpTracesProto(bytes, maxPublicSpans)
						: parseJsonObject(bytes);
				const result = spanRows(body, label, now, { mode: "public", maxSpans: maxPublicSpans });
				rows = result.rows;
				dropped = result.dropped;
			} catch (e) {
				return e instanceof Reject
					? reply(e.status, reasonForStatus(e.status), 0, e.dropped)
					: reply(400);
			}
			await sendAll(env.SPANS, rows);
			return reply(200, "ok", rows.length, dropped, {
				body: media === "proto" ? new Uint8Array(0) : "{}",
				contentType: media === "proto" ? "application/x-protobuf" : "application/json",
			});
		}

		if (path === "/v1/metrics") {
			if (request.method !== "POST") return reply(405);
			const hasAuth = request.headers.has("authorization");
			const hasCfToken = request.headers.has("x-cf-telemetry-token");
			const hasPubKey = request.headers.has("x-telemetry-key");
			const authCount = Number(hasAuth) + Number(hasCfToken) + Number(hasPubKey);
			if (authCount !== 1) {
				return reply(401, authCount > 1 ? "conflicting_auth" : "unauthorized");
			}
			if (hasPubKey) {
				const publicProjects = validatePublicProjects(
					env.PUBLIC_PROJECTS,
					env.OTLP_ISSUERS,
					env.CF_WORKER_PROJECTS,
				);
				if (publicProjects === null) return reply(503, "invalid_config");
				const auth = authenticatePublicKey(
					request.headers.get("x-telemetry-key"),
					publicProjects,
					"metrics",
				);
				return auth.ok ? reply(403, "signal_forbidden") : reply(auth.status, auth.reason);
			}
			if (hasCfToken) {
				if (env.CF_WORKER_PROJECTS !== undefined && !isPlainObject(env.CF_WORKER_PROJECTS)) {
					return reply(503, "invalid_config");
				}
				const tokens = parseCfOtlpTokens(env.CF_OTLP_TOKENS);
				if (!tokens) {
					if (
						(env.CF_WORKER_PROJECTS && Object.keys(env.CF_WORKER_PROJECTS).length > 0) ||
						env.CF_OTLP_TOKENS !== undefined
					) {
						return reply(503, "invalid_config");
					}
					return reply(401, "unauthorized");
				}
				const ok = await verifyCfOtlpToken(request.headers.get("x-cf-telemetry-token") ?? "", tokens);
				return ok ? reply(403, "signal_forbidden") : reply(401, "unauthorized");
			}
			const auth = await authenticateOidc(request, env.OTLP_ISSUERS ?? [], "metrics");
			if (!auth.ok) return reply(auth.status, auth.reason);
			label = auth.project;
			const media = parseOtlpMediaType(request);
			if (!media) return reply(415);
			const encoding = parseEncoding(request);
			if (!encoding) return reply(415);
			if (!env.METRICS || !env.QUOTA) return reply(503, "missing_binding");
			if (!(await env.QUOTA.limit({ key: `otlp:${label}` })).success) return reply(429);
			let rows: MetricRow[];
			let dropped: number;
			try {
				const bytes = await read(request, maxOtlp, encoding === "gzip", maxOtlp);
				const body =
					media === "proto"
						? decodeOtlpMetricsProto(bytes, maxMetricPoints)
						: parseJsonObject(bytes);
				const result = await metricRows(body, label, now, maxMetricPoints);
				rows = result.rows;
				dropped = result.dropped;
			} catch (e) {
				return e instanceof Reject
					? reply(e.status, reasonForStatus(e.status), 0, e.dropped)
					: reply(400);
			}
			await sendAll(env.METRICS, rows);
			return reply(200, "ok", rows.length, dropped, {
				body: media === "proto" ? new Uint8Array(0) : "{}",
				contentType: media === "proto" ? "application/x-protobuf" : "application/json",
			});
		}

		return reply(404);
	} catch {
		return reply(503, "internal_error");
	}
}
