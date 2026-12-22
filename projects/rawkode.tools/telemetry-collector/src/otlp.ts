import { safeAttributes, scrubText } from "@rawkodeacademy/worker-telemetry/scrub";
import { digest } from "./rows";

// OTLP/JSON metrics and traces to rows. As with errors and logs, a row is
// rebuilt field by field and nothing else is kept.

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
const maxAttributes = 32;
const maxEvents = 8;

// OTLP/JSON writes 64-bit integers as strings.
function num(value: unknown): number | null {
	const n = typeof value === "string" && value !== "" ? Number(value) : value;
	return typeof n === "number" && Number.isFinite(n) ? n : null;
}

const written = (n: number | null) => (n === null ? "" : String(n));

const ms = (nanos: unknown) => {
	const n = num(nanos);
	return n && n > 0 ? n / 1e6 : null;
};

function at(nanos: unknown, received: number) {
	const time = ms(nanos);
	// A day late at most and five minutes early, or the clock is wrong.
	const ok = time !== null && time > received - 86_400_000 && time < received + 300_000;
	return new Date(ok ? time : received).toISOString();
}

function plain(attributes: unknown): Obj {
	const out: Obj = {};
	for (const { key, value } of list(attributes)) {
		if (typeof key !== "string") continue;
		const v = obj(value);
		out[key] = v.stringValue ?? v.boolValue ?? num(v.intValue) ?? num(v.doubleValue);
	}
	return out;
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

function safe(attributes: unknown) {
	const all = plain(attributes);
	const out = safeAttributes(all, maxAttributes);
	for (const key of allowed) {
		if (typeof all[key] === "string") out[key] = scrubText(all[key], 256);
	}
	// Sorted, so the same attributes are the same text and can be grouped on.
	return JSON.stringify(out, Object.keys(out).sort());
}

function source(resource: unknown) {
	const all = plain(obj(resource).attributes);
	return {
		service: text(all["service.name"]) || "unknown",
		instance: text(all["service.instance.id"]),
		environment: text(all["deployment.environment.name"], 32) || "unknown",
		release: text(all["service.version"], 64),
	};
}

export async function metricRows(body: unknown, project: string, received: number) {
	const rows: MetricRow[] = [];
	let dropped = 0;
	for (const resource of list(obj(body).resourceMetrics)) {
		const from = source(resource.resource);
		for (const scope of list(resource.scopeMetrics)) {
			for (const metric of list(scope.metrics)) {
				const name = text(metric.name);
				const kind = (["sum", "gauge", "histogram"] as const).find((k) => metric[k]);
				if (!name || !kind) {
					dropped++;
					continue;
				}
				const data = obj(metric[kind]);
				const temporality =
					kind === "gauge" ? "" : data.aggregationTemporality === 1 ? "delta" : "cumulative";
				for (const point of list(data.dataPoints)) {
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
							JSON.stringify([project, from, obj(scope.scope).name, name, point.attributes, observed_at]),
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

export function spanRows(body: unknown, project: string, received: number) {
	const rows: SpanRow[] = [];
	let dropped = 0;
	for (const resource of list(obj(body).resourceSpans)) {
		const from = source(resource.resource);
		for (const scope of list(resource.scopeSpans)) {
			for (const span of list(scope.spans)) {
				const trace_id = String(span.traceId ?? "").toLowerCase();
				const span_id = String(span.spanId ?? "").toLowerCase();
				const parent = String(span.parentSpanId ?? "").toLowerCase();
				const start = ms(span.startTimeUnixNano);
				const end = ms(span.endTimeUnixNano);
				if (!/^[0-9a-f]{32}$/.test(trace_id) || !/^[0-9a-f]{16}$/.test(span_id) || !start || !end) {
					dropped++;
					continue;
				}
				const status = obj(span.status);
				rows.push({
					trace_id,
					span_id,
					parent_span_id: /^[0-9a-f]{16}$/.test(parent) ? parent : "",
					project,
					...from,
					name: scrubText(span.name, 128),
					kind: kinds[num(span.kind) ?? 0] ?? "unspecified",
					started_at: at(span.startTimeUnixNano, received),
					received_at: new Date(received).toISOString(),
					duration_ms: written(Math.max(0, Math.round((end - start) * 1000) / 1000)),
					status: status.code === 2 ? "error" : status.code === 1 ? "ok" : "unset",
					status_message: scrubText(status.message, 512),
					attributes: safe(span.attributes),
					events: JSON.stringify(
						list(span.events)
							.slice(0, maxEvents)
							.map((event) => ({
								name: scrubText(event.name, 128),
								at: at(event.timeUnixNano, received),
								attributes: JSON.parse(safe(event.attributes)),
							})),
					),
				});
			}
		}
	}
	return { rows, dropped };
}
