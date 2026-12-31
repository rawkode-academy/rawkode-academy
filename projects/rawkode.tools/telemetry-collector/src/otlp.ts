import { safeAttributes, scrubText, templatePath } from "@rawkodeacademy/worker-telemetry/scrub";
import { Reject } from "./envelope";
import { digest } from "./rows";

// OTLP/JSON (and decoded proto3) metrics and traces to rows. As with errors
// and logs, a row is rebuilt field by field and nothing else is kept.

export interface MetricRow {
	point_id: string;
	project: string;
	service: string;
	instance: string;
	environment: string;
	release: string;
	metric: string;
	kind: "sum" | "gauge" | "histogram";
	unit: string;
	temporality: "delta" | "cumulative" | "";
	started_at: string;
	observed_at: string;
	received_at: string;
	// Numbers are text, empty when there is none: the pipeline's
	// json_get_float loses negative ones, so its SQL casts text instead.
	// Sums and gauges.
	value: string;
	// Histograms.
	count: string;
	total: string;
	min: string;
	max: string;
	// Upper bounds, and the count in each bucket (one more than the bounds).
	bounds: string;
	buckets: string;
	attributes: string;
}

export interface SpanRow {
	trace_id: string;
	span_id: string;
	parent_span_id: string;
	project: string;
	service: string;
	instance: string;
	environment: string;
	release: string;
	name: string;
	kind: string;
	started_at: string;
	received_at: string;
	duration_ms: string;
	status: "unset" | "ok" | "error";
	status_message: string;
	attributes: string;
	events: string;
}

type Obj = Record<string, unknown>;
const obj = (value: unknown): Obj =>
	value && typeof value === "object" && !Array.isArray(value) ? (value as Obj) : {};
const list = (value: unknown): Obj[] => (Array.isArray(value) ? value.map(obj) : []);
const text = (value: unknown, max = 128) =>
	typeof value === "string" && /^[\w $./:@{}<>*-]+$/.test(value) ? value.slice(0, max) : "";
const kinds = ["unspecified", "internal", "server", "client", "producer", "consumer"];
const projectPattern = /^[a-z0-9][a-z0-9-]{1,62}$/;
const hex32 = /^[0-9a-f]{32}$/;
const hex16 = /^[0-9a-f]{16}$/;
const decimalU64 = /^\d{1,20}$/;
const decimalI64 = /^-?\d{1,20}$/;
const maxUint64 = 0xffffffffffffffffn;
const maxAttributes = 32;
const maxEvents = 8;
const publicMaxAttributes = 16;
const publicMaxEvents = 4;
const defaultMaxMetricPoints = 10_000;
const defaultMaxSpans = 2_000;
const publicMaxSpans = 64;
const forbiddenKeys = new Set(["__proto__", "constructor", "prototype"]);

// OTLP/JSON writes 64-bit integers as strings.
function num(value: unknown): number | null {
	const n = typeof value === "string" && decimalI64.test(value)
		? Number(value)
		: typeof value === "string" && value !== "" && !/\s/.test(value)
			? Number(value)
			: value;
	return typeof n === "number" && Number.isFinite(n) ? n : null;
}

const written = (n: number | null) => (n === null ? "" : String(n));

function nanosBigInt(value: unknown): bigint | null {
	if (typeof value === "string" && decimalU64.test(value)) {
		const ns = BigInt(value);
		return ns > 0n && ns <= maxUint64 ? ns : null;
	}
	if (typeof value === "number" && Number.isFinite(value) && value > 0) {
		const ns = BigInt(Math.trunc(value));
		return ns > 0n && ns <= maxUint64 ? ns : null;
	}
	return null;
}

function durationMsFromNanos(startNs: bigint, endNs: bigint): string {
	return endNs > startNs ? String(Number(endNs - startNs) / 1e6) : "0";
}

function at(nanos: unknown, received: number) {
	const ns = nanosBigInt(nanos);
	const time = ns !== null ? Number(ns) / 1e6 : null;
	// A day late at most and five minutes early, or the clock is wrong.
	const ok = time !== null && time > received - 86_400_000 && time < received + 300_000;
	return new Date(ok ? time : received).toISOString();
}

function plain(attributes: unknown): Obj {
	const out = Object.create(null) as Obj;
	for (const { key, value } of list(attributes)) {
		if (typeof key !== "string" || forbiddenKeys.has(key)) continue;
		const v = obj(value);
		if (typeof v.stringValue === "string") out[key] = v.stringValue;
		else if (typeof v.boolValue === "boolean") out[key] = v.boolValue;
		else out[key] = num(v.intValue) ?? num(v.doubleValue);
	}
	return out;
}

function canonicalizeAnyValue(raw: unknown): Obj {
	const v = obj(raw);
	if (typeof v.stringValue === "string") return { stringValue: v.stringValue };
	if (typeof v.boolValue === "boolean") return { boolValue: v.boolValue };
	if (typeof v.intValue === "string" && decimalI64.test(v.intValue)) {
		return { intValue: v.intValue };
	}
	if (typeof v.intValue === "number" && Number.isSafeInteger(v.intValue)) {
		return { intValue: String(v.intValue) };
	}
	if (typeof v.doubleValue === "number" && Number.isFinite(v.doubleValue)) {
		return { doubleValue: v.doubleValue };
	}
	if (v.arrayValue && typeof v.arrayValue === "object" && !Array.isArray(v.arrayValue)) {
		const values = obj(v.arrayValue).values;
		return {
			arrayValue: {
				values: Array.isArray(values) ? values.map(canonicalizeAnyValue) : [],
			},
		};
	}
	if (v.kvlistValue && typeof v.kvlistValue === "object" && !Array.isArray(v.kvlistValue)) {
		const values = obj(v.kvlistValue).values;
		return {
			kvlistValue: {
				values: Array.isArray(values)
					? values.map((entry) => {
							const kv = obj(entry);
							return {
								key: typeof kv.key === "string" ? kv.key : "",
								value: canonicalizeAnyValue(kv.value),
							};
						})
					: [],
			},
		};
	}
	if (typeof v.bytesValue === "string") return { bytesValue: v.bytesValue };
	return {};
}

// Canonicalize empty/omitted point.attributes to undefined and normalize
// intValue to decimal strings so JSON and proto3 yield identical point_id.
function canonicalizePointAttributes(raw: unknown): unknown {
	if (!Array.isArray(raw) || raw.length === 0) return undefined;
	return raw.map((entry) => {
		const kv = obj(entry);
		return {
			key: typeof kv.key === "string" ? kv.key : "",
			value: canonicalizeAnyValue(kv.value),
		};
	});
}

// Keys the general rule drops for how they look, though their values name parts
// of the code, Git refs, how a caller signed in (session, token, none) and what
// software it runs.
const allowed = [
	"action_name",
	"ref_name",
	"rivet.action.name",
	"rivet.actor.name",
	"tartan.client.credentials",
	"tx_name",
	"user_agent.original",
];

const publicAllowed = allowed.filter((key) => key !== "user_agent.original");

function safe(attributes: unknown, limit = maxAttributes, extraAllowed = allowed) {
	const all = plain(attributes);
	const out = safeAttributes(all, limit);
	for (const key of extraAllowed) {
		if (Object.keys(out).length >= limit) break;
		if (typeof all[key] === "string") out[key] = scrubText(all[key], 256);
	}
	// Sorted, so the same attributes are the same text and can be grouped on.
	return JSON.stringify(out, Object.keys(out).sort());
}

function source(resource: unknown, dropInstance = false) {
	const all = plain(obj(resource).attributes);
	return {
		service: text(all["service.name"]) || "unknown",
		instance: dropInstance ? "" : text(all["service.instance.id"]),
		environment: text(all["deployment.environment.name"], 32) || "unknown",
		release: text(all["service.version"], 64),
	};
}

function normalizeHexId(value: unknown, pattern: RegExp): string {
	if (typeof value !== "string") return "";
	const lower = value.toLowerCase();
	return pattern.test(lower) && !/^0+$/.test(lower) ? lower : "";
}

export async function metricRows(
	body: unknown,
	project: string,
	received: number,
	maxPoints = defaultMaxMetricPoints,
) {
	const rows: MetricRow[] = [];
	let dropped = 0;
	let seen = 0;
	for (const resource of list(obj(body).resourceMetrics)) {
		const from = source(resource.resource);
		for (const scope of list(resource.scopeMetrics)) {
			const rawScopeName = obj(scope.scope).name;
			const scopeName =
				typeof rawScopeName === "string" && rawScopeName.length > 0 ? rawScopeName : undefined;
			for (const metric of list(scope.metrics)) {
				const name = text(metric.name);
				const kind = (["sum", "gauge", "histogram"] as const).find(
					(k) => metric[k] && typeof metric[k] === "object" && !Array.isArray(metric[k]),
				);
				if (!name || !kind) {
					dropped++;
					continue;
				}
				const data = obj(metric[kind]);
				const temporality =
					kind === "gauge" ? "" : data.aggregationTemporality === 1 ? "delta" : "cumulative";
				for (const point of list(data.dataPoints)) {
					if (++seen > maxPoints) throw new Reject(413);
					const histogram = kind === "histogram";
					const value = histogram ? null : (num(point.asDouble) ?? num(point.asInt));
					const count = histogram ? num(point.count) : null;
					// A counter that did not move says nothing, and most did not.
					if (temporality === "delta" && !(histogram ? count : value)) continue;
					if (value === null && count === null) {
						dropped++;
						continue;
					}
					const attributes = safe(point.attributes);
					const observed_at = at(point.timeUnixNano, received);
					rows.push({
						// Over what was sent, so two points that only differ in an
						// attribute we drop stay two points.
						point_id: await digest(
							JSON.stringify([
								project,
								from,
								scopeName,
								name,
								canonicalizePointAttributes(point.attributes),
								observed_at,
							]),
						),
						project,
						...from,
						metric: name,
						kind,
						unit: text(metric.unit, 32),
						temporality,
						started_at: at(point.startTimeUnixNano, received),
						observed_at,
						received_at: new Date(received).toISOString(),
						value: written(value),
						count: written(count),
						total: histogram ? written(num(point.sum)) : "",
						min: histogram ? written(num(point.min)) : "",
						max: histogram ? written(num(point.max)) : "",
						bounds: histogram ? numbers(point.explicitBounds) : "",
						buckets: histogram ? numbers(point.bucketCounts) : "",
						attributes,
					});
				}
			}
		}
	}
	return { rows, dropped };
}

const numbers = (value: unknown) =>
	JSON.stringify((Array.isArray(value) ? value : []).slice(0, 64).map((n) => num(n) ?? 0));

export interface SpanRowsOptions {
	mode?: "oidc" | "public";
	maxSpans?: number;
}

export function spanRows(
	body: unknown,
	project: string,
	received: number,
	options: SpanRowsOptions = {},
) {
	const isPublic = options.mode === "public";
	const maxSpans = options.maxSpans ?? (isPublic ? publicMaxSpans : defaultMaxSpans);
	const attrLimit = isPublic ? publicMaxAttributes : maxAttributes;
	const eventLimit = isPublic ? publicMaxEvents : maxEvents;
	const extraAllowed = isPublic ? publicAllowed : allowed;
	const rows: SpanRow[] = [];
	let dropped = 0;
	let seen = 0;
	for (const resource of list(obj(body).resourceSpans)) {
		const from = source(resource.resource, isPublic);
		for (const scope of list(resource.scopeSpans)) {
			for (const span of list(scope.spans)) {
				if (++seen > maxSpans) throw new Reject(413);
				const trace_id = normalizeHexId(span.traceId, hex32);
				const span_id = normalizeHexId(span.spanId, hex16);
				const parent = normalizeHexId(span.parentSpanId, hex16);
				const startNs = nanosBigInt(span.startTimeUnixNano);
				const endNs = nanosBigInt(span.endTimeUnixNano);
				if (!trace_id || !span_id || startNs === null || endNs === null) {
					dropped++;
					continue;
				}
				const status = obj(span.status);
				rows.push({
					trace_id,
					span_id,
					parent_span_id: parent,
					project,
					...from,
					name: scrubText(span.name, 128),
					kind: kinds[num(span.kind) ?? 0] ?? "unspecified",
					started_at: at(span.startTimeUnixNano, received),
					received_at: new Date(received).toISOString(),
					duration_ms: durationMsFromNanos(startNs, endNs),
					status: status.code === 2 ? "error" : status.code === 1 ? "ok" : "unset",
					status_message: scrubText(status.message, 512),
					attributes: safe(span.attributes, attrLimit, extraAllowed),
					events: JSON.stringify(
						list(span.events)
							.slice(0, eventLimit)
							.map((event) => ({
								name: scrubText(event.name, 128),
								at: at(event.timeUnixNano, received),
								attributes: JSON.parse(safe(event.attributes, attrLimit, extraAllowed)),
							})),
					),
				});
			}
		}
	}
	return { rows, dropped };
}

// Dedicated Cloudflare Workers native OTLP allowlist builder, bypassing
// safeAttributes() so network.protocol.name survives and headers, SQL, KV/R2
// keys, raw URLs, and client IPs are dropped by default.
const CF_ALLOWED_SPAN_ATTRS = new Set([
	"http.request.method",
	"http.method",
	"http.response.status_code",
	"http.status_code",
	"url.scheme",
	"network.protocol.name",
	"network.protocol.version",
	"cloud.provider",
	"cloud.platform",
	"faas.trigger",
	"cloudflare.outcome",
	"cloudflare.binding.type",
	"db.system",
	"rpc.system",
	"rpc.service",
	"rpc.method",
]);

const CF_OPAQUE_ID_ATTRS = new Set(["faas.invocation_id", "cloudflare.ray_id"]);
const cfOpaqueIdPattern = /^[A-Za-z0-9-]{8,64}$/;
const cfExceptionTypePattern = /^[A-Za-z0-9_$.:-]{1,128}$/;

function cfSafeSpanAttributes(all: Obj): string {
	const out: Obj = {};
	const setAttr = (key: string, value: string | number | boolean) => {
		if (Object.keys(out).length >= maxAttributes && !(key in out)) return;
		out[key] = value;
	};
	for (const key of CF_ALLOWED_SPAN_ATTRS) {
		const value = all[key];
		if (typeof value === "string") setAttr(key, scrubText(value, 256));
		else if (typeof value === "number" && Number.isFinite(value)) setAttr(key, value);
		else if (typeof value === "boolean") setAttr(key, value);
	}
	for (const key of CF_OPAQUE_ID_ATTRS) {
		const value = all[key];
		if (typeof value === "string" && cfOpaqueIdPattern.test(value)) {
			setAttr(key, value);
		}
	}
	if (typeof all["http.route"] === "string" && all["http.route"].length > 0) {
		setAttr("http.route", templatePath(all["http.route"], 256));
	}
	if (typeof all["url.path"] === "string" && all["url.path"].length > 0) {
		setAttr("url.path", templatePath(all["url.path"], 256));
	} else {
		const rawUrl =
			typeof all["url.full"] === "string"
				? all["url.full"]
				: typeof all["http.url"] === "string"
					? all["http.url"]
					: undefined;
		if (rawUrl) setAttr("url.path", templatePath(rawUrl, 256));
	}
	return JSON.stringify(out, Object.keys(out).sort());
}

function cfSafeEventAttributes(rawAttributes: unknown): Record<string, string> {
	const all = plain(rawAttributes);
	const out: Record<string, string> = {};
	if (typeof all["exception.type"] === "string" && cfExceptionTypePattern.test(all["exception.type"])) {
		out["exception.type"] = all["exception.type"];
	}
	if (typeof all["exception.message"] === "string") {
		out["exception.message"] = scrubText(all["exception.message"], 256);
	}
	return out;
}

export interface CfSpanResult {
	rows: SpanRow[];
	dropped: number;
	listedWorkers: number;
	unlistedWorkers: number;
	matchedProjects: Set<string>;
}

export function cfSpanRows(
	body: unknown,
	workerProjects: Readonly<Record<string, string>>,
	received: number,
	maxSpans = defaultMaxSpans,
): CfSpanResult {
	const rows: SpanRow[] = [];
	const matchedProjects = new Set<string>();
	let dropped = 0;
	let listedWorkers = 0;
	let unlistedWorkers = 0;
	let seen = 0;

	for (const resourceSpan of list(obj(body).resourceSpans)) {
		const scopes = list(resourceSpan.scopeSpans);
		let entrySpanCount = 0;
		for (const scope of scopes) {
			entrySpanCount += Array.isArray(scope.spans) ? scope.spans.length : 0;
		}
		seen += entrySpanCount;
		if (seen > maxSpans) throw new Reject(413);

		const resAttrs = plain(obj(resourceSpan.resource).attributes);
		const serviceName = resAttrs["service.name"];
		const mappedProject =
			typeof serviceName === "string" &&
			Object.prototype.hasOwnProperty.call(workerProjects, serviceName)
				? workerProjects[serviceName]
				: undefined;
		if (!mappedProject || !projectPattern.test(mappedProject)) {
			unlistedWorkers++;
			dropped += entrySpanCount;
			continue;
		}

		listedWorkers++;
		matchedProjects.add(mappedProject);
		const service = text(serviceName) || "unknown";
		const instance = text(resAttrs["service.instance.id"]);
		const environment = text(resAttrs["deployment.environment.name"], 32) || "unknown";
		const resRelease =
			text(resAttrs["cloudflare.script_version.id"], 64) ||
			text(resAttrs["faas.version"], 64) ||
			text(resAttrs["service.version"], 64);

		for (const scope of scopes) {
			for (const span of list(scope.spans)) {
				const trace_id = normalizeHexId(span.traceId, hex32);
				const span_id = normalizeHexId(span.spanId, hex16);
				const parent = normalizeHexId(span.parentSpanId, hex16);
				const startNs = nanosBigInt(span.startTimeUnixNano);
				const endNs = nanosBigInt(span.endTimeUnixNano);
				if (!trace_id || !span_id || startNs === null || endNs === null) {
					dropped++;
					continue;
				}
				const spanAttrs = plain(span.attributes);
				const release =
					resRelease ||
					text(spanAttrs["cloudflare.script_version.id"], 64) ||
					text(spanAttrs["faas.version"], 64);
				const status = obj(span.status);
				rows.push({
					trace_id,
					span_id,
					parent_span_id: parent,
					project: mappedProject,
					service,
					instance,
					environment,
					release,
					name: scrubText(span.name, 128),
					kind: kinds[num(span.kind) ?? 0] ?? "unspecified",
					started_at: at(span.startTimeUnixNano, received),
					received_at: new Date(received).toISOString(),
					duration_ms: durationMsFromNanos(startNs, endNs),
					status: status.code === 2 ? "error" : status.code === 1 ? "ok" : "unset",
					status_message: scrubText(status.message, 512),
					attributes: cfSafeSpanAttributes(spanAttrs),
					events: JSON.stringify(
						list(span.events)
							.slice(0, maxEvents)
							.map((event) => ({
								name: scrubText(event.name, 128),
								at: at(event.timeUnixNano, received),
								attributes: cfSafeEventAttributes(event.attributes),
							})),
					),
				});
			}
		}
	}
	return { rows, dropped, listedWorkers, unlistedWorkers, matchedProjects };
}
