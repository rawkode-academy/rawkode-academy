// DEV-ONLY reference proto3 encoder and canonical fixtures for differential
// tests and workerd E2E. Never import this file from src/.

interface ProtoAnyValue {
	stringValue?: string;
	boolValue?: boolean;
	intValue?: bigint | string | number;
	doubleValue?: number;
	arrayValue?: { values?: ProtoAnyValue[] };
	kvlistValue?: { values?: ProtoKeyValue[] };
	bytesValue?: Uint8Array;
}

interface ProtoKeyValue {
	key: string;
	value?: ProtoAnyValue;
}

interface ProtoSpanEvent {
	timeUnixNano?: bigint | string;
	name?: string;
	attributes?: ProtoKeyValue[];
}

interface ProtoSpan {
	traceId?: Uint8Array | string;
	spanId?: Uint8Array | string;
	parentSpanId?: Uint8Array | string;
	name?: string;
	kind?: number;
	startTimeUnixNano?: bigint | string;
	endTimeUnixNano?: bigint | string;
	attributes?: ProtoKeyValue[];
	events?: ProtoSpanEvent[];
	status?: { message?: string; code?: number };
}

export interface ProtoTracesRequest {
	resourceSpans?: Array<{
		resource?: { attributes?: ProtoKeyValue[] };
		scopeSpans?: Array<{
			scope?: { name?: string };
			spans?: ProtoSpan[];
		}>;
	}>;
}

interface ProtoNumberPoint {
	startTimeUnixNano?: bigint | string;
	timeUnixNano?: bigint | string;
	asDouble?: number;
	asInt?: bigint | string | number;
	attributes?: ProtoKeyValue[];
}

interface ProtoHistogramPoint {
	startTimeUnixNano?: bigint | string;
	timeUnixNano?: bigint | string;
	count?: bigint | string | number;
	sum?: number;
	min?: number;
	max?: number;
	bucketCounts?: Array<bigint | string | number>;
	explicitBounds?: number[];
	attributes?: ProtoKeyValue[];
}

interface ProtoMetric {
	name?: string;
	unit?: string;
	gauge?: { dataPoints?: ProtoNumberPoint[] };
	sum?: {
		dataPoints?: ProtoNumberPoint[];
		aggregationTemporality?: number;
		isMonotonic?: boolean;
	};
	histogram?: {
		dataPoints?: ProtoHistogramPoint[];
		aggregationTemporality?: number;
	};
}

export interface ProtoMetricsRequest {
	resourceMetrics?: Array<{
		resource?: { attributes?: ProtoKeyValue[] };
		scopeMetrics?: Array<{
			scope?: { name?: string };
			metrics?: ProtoMetric[];
		}>;
	}>;
}

export interface EncodeOptions {
	packed?: boolean;
}

const textEncoder = new TextEncoder();

class Writer {
	private chunks: Uint8Array[] = [];

	private push(bytes: Uint8Array): void {
		this.chunks.push(bytes);
	}

	varint(raw: bigint | number): void {
		let v = BigInt.asUintN(64, BigInt(raw));
		const out: number[] = [];
		while (v >= 0x80n) {
			out.push(Number((v & 0x7fn) | 0x80n));
			v >>= 7n;
		}
		out.push(Number(v));
		this.push(new Uint8Array(out));
	}

	tag(fieldNumber: number, wireType: number): void {
		this.varint((BigInt(fieldNumber) << 3n) | BigInt(wireType));
	}

	fixed64(raw: bigint | string | number): void {
		const buf = new ArrayBuffer(8);
		new DataView(buf).setBigUint64(0, BigInt.asUintN(64, BigInt(raw)), true);
		this.push(new Uint8Array(buf));
	}

	sfixed64(raw: bigint | string | number): void {
		const buf = new ArrayBuffer(8);
		new DataView(buf).setBigInt64(0, BigInt.asIntN(64, BigInt(raw)), true);
		this.push(new Uint8Array(buf));
	}

	double(value: number): void {
		const buf = new ArrayBuffer(8);
		new DataView(buf).setFloat64(0, value, true);
		this.push(new Uint8Array(buf));
	}

	bytes(fieldNumber: number, value: Uint8Array): void {
		this.tag(fieldNumber, 2);
		this.varint(value.byteLength);
		this.push(value);
	}

	string(fieldNumber: number, value: string): void {
		this.bytes(fieldNumber, textEncoder.encode(value));
	}

	message(fieldNumber: number, fn: (w: Writer) => void): void {
		const inner = new Writer();
		fn(inner);
		this.bytes(fieldNumber, inner.finish());
	}

	finish(): Uint8Array {
		let total = 0;
		for (const chunk of this.chunks) total += chunk.byteLength;
		const out = new Uint8Array(total);
		let offset = 0;
		for (const chunk of this.chunks) {
			out.set(chunk, offset);
			offset += chunk.byteLength;
		}
		return out;
	}
}

function hexToBytes(hex: string): Uint8Array {
	const out = new Uint8Array(hex.length / 2);
	for (let i = 0; i < out.length; i++) {
		out[i] = Number.parseInt(hex.slice(i * 2, i * 2 + 2), 16);
	}
	return out;
}

function writeAnyValue(w: Writer, value: ProtoAnyValue): void {
	if (value.stringValue !== undefined) {
		w.string(1, value.stringValue);
	} else if (value.boolValue !== undefined) {
		w.tag(2, 0);
		w.varint(value.boolValue ? 1 : 0);
	} else if (value.intValue !== undefined) {
		w.tag(3, 0);
		w.varint(BigInt.asIntN(64, BigInt(value.intValue)));
	} else if (value.doubleValue !== undefined) {
		w.tag(4, 1);
		w.double(value.doubleValue);
	} else if (value.arrayValue !== undefined) {
		w.message(5, (arr) => {
			for (const item of value.arrayValue!.values ?? []) {
				arr.message(1, (v) => writeAnyValue(v, item));
			}
		});
	} else if (value.kvlistValue !== undefined) {
		w.message(6, (kvlist) => {
			for (const kv of value.kvlistValue!.values ?? []) {
				kvlist.message(1, (entry) => writeKeyValue(entry, kv));
			}
		});
	} else if (value.bytesValue !== undefined) {
		w.bytes(7, value.bytesValue);
	}
}

function writeKeyValue(w: Writer, kv: ProtoKeyValue): void {
	if (kv.key) w.string(1, kv.key);
	if (kv.value) w.message(2, (v) => writeAnyValue(v, kv.value!));
}

function writeResource(w: Writer, resource: { attributes?: ProtoKeyValue[] }): void {
	for (const attr of resource.attributes ?? []) {
		w.message(1, (kv) => writeKeyValue(kv, attr));
	}
}

function writeScope(w: Writer, scope: { name?: string }): void {
	if (scope.name) w.string(1, scope.name);
}

export function encodeOtlpTracesProto(request: ProtoTracesRequest): Uint8Array {
	const w = new Writer();
	for (const rs of request.resourceSpans ?? []) {
		w.message(1, (rw) => {
			if (rs.resource) rw.message(1, (res) => writeResource(res, rs.resource!));
			for (const ss of rs.scopeSpans ?? []) {
				rw.message(2, (sw) => {
					if (ss.scope) sw.message(1, (sc) => writeScope(sc, ss.scope!));
					for (const span of ss.spans ?? []) {
						sw.message(2, (sp) => {
							if (span.traceId !== undefined) {
								sp.bytes(1, typeof span.traceId === "string" ? hexToBytes(span.traceId) : span.traceId);
							}
							if (span.spanId !== undefined) {
								sp.bytes(2, typeof span.spanId === "string" ? hexToBytes(span.spanId) : span.spanId);
							}
							if (span.parentSpanId !== undefined && span.parentSpanId !== "") {
								sp.bytes(
									4,
									typeof span.parentSpanId === "string"
										? hexToBytes(span.parentSpanId)
										: span.parentSpanId,
								);
							}
							if (span.name) sp.string(5, span.name);
							if (span.kind !== undefined && span.kind !== 0) {
								sp.tag(6, 0);
								sp.varint(span.kind);
							}
							if (span.startTimeUnixNano !== undefined) {
								sp.tag(7, 1);
								sp.fixed64(span.startTimeUnixNano);
							}
							if (span.endTimeUnixNano !== undefined) {
								sp.tag(8, 1);
								sp.fixed64(span.endTimeUnixNano);
							}
							for (const attr of span.attributes ?? []) {
								sp.message(9, (kv) => writeKeyValue(kv, attr));
							}
							for (const ev of span.events ?? []) {
								sp.message(11, (ew) => {
									if (ev.timeUnixNano !== undefined) {
										ew.tag(1, 1);
										ew.fixed64(ev.timeUnixNano);
									}
									if (ev.name) ew.string(2, ev.name);
									for (const attr of ev.attributes ?? []) {
										ew.message(3, (kv) => writeKeyValue(kv, attr));
									}
								});
							}
							if (span.status) {
								sp.message(15, (stw) => {
									if (span.status!.message) stw.string(2, span.status!.message);
									if (span.status!.code !== undefined && span.status!.code !== 0) {
										stw.tag(3, 0);
										stw.varint(span.status!.code);
									}
								});
							}
						});
					}
				});
			}
		});
	}
	return w.finish();
}

function writeNumberPoint(w: Writer, point: ProtoNumberPoint): void {
	if (point.startTimeUnixNano !== undefined) {
		w.tag(2, 1);
		w.fixed64(point.startTimeUnixNano);
	}
	if (point.timeUnixNano !== undefined) {
		w.tag(3, 1);
		w.fixed64(point.timeUnixNano);
	}
	if (point.asDouble !== undefined) {
		w.tag(4, 1);
		w.double(point.asDouble);
	} else if (point.asInt !== undefined) {
		w.tag(6, 1);
		w.sfixed64(point.asInt);
	}
	for (const attr of point.attributes ?? []) {
		w.message(7, (kv) => writeKeyValue(kv, attr));
	}
}

function writeHistogramPoint(
	w: Writer,
	point: ProtoHistogramPoint,
	packed: boolean,
): void {
	if (point.startTimeUnixNano !== undefined) {
		w.tag(2, 1);
		w.fixed64(point.startTimeUnixNano);
	}
	if (point.timeUnixNano !== undefined) {
		w.tag(3, 1);
		w.fixed64(point.timeUnixNano);
	}
	if (point.count !== undefined && BigInt(point.count) !== 0n) {
		w.tag(4, 1);
		w.fixed64(point.count);
	}
	if (point.sum !== undefined) {
		w.tag(5, 1);
		w.double(point.sum);
	}
	if (point.bucketCounts?.length) {
		if (packed) {
			const p = new Writer();
			for (const count of point.bucketCounts) p.fixed64(count);
			w.bytes(6, p.finish());
		} else {
			for (const count of point.bucketCounts) {
				w.tag(6, 1);
				w.fixed64(count);
			}
		}
	}
	if (point.explicitBounds?.length) {
		if (packed) {
			const p = new Writer();
			for (const bound of point.explicitBounds) p.double(bound);
			w.bytes(7, p.finish());
		} else {
			for (const bound of point.explicitBounds) {
				w.tag(7, 1);
				w.double(bound);
			}
		}
	}
	for (const attr of point.attributes ?? []) {
		w.message(9, (kv) => writeKeyValue(kv, attr));
	}
	if (point.min !== undefined) {
		w.tag(11, 1);
		w.double(point.min);
	}
	if (point.max !== undefined) {
		w.tag(12, 1);
		w.double(point.max);
	}
}

export function encodeOtlpMetricsProto(
	request: ProtoMetricsRequest,
	options: EncodeOptions = {},
): Uint8Array {
	const packed = options.packed ?? true;
	const w = new Writer();
	for (const rm of request.resourceMetrics ?? []) {
		w.message(1, (rw) => {
			if (rm.resource) rw.message(1, (res) => writeResource(res, rm.resource!));
			for (const sm of rm.scopeMetrics ?? []) {
				rw.message(2, (sw) => {
					if (sm.scope) sw.message(1, (sc) => writeScope(sc, sm.scope!));
					for (const metric of sm.metrics ?? []) {
						sw.message(2, (mw) => {
							if (metric.name) mw.string(1, metric.name);
							if (metric.unit) mw.string(3, metric.unit);
							if (metric.gauge) {
								mw.message(5, (gw) => {
									for (const dp of metric.gauge!.dataPoints ?? []) {
										gw.message(1, (pw) => writeNumberPoint(pw, dp));
									}
								});
							} else if (metric.sum) {
								mw.message(7, (sumw) => {
									for (const dp of metric.sum!.dataPoints ?? []) {
										sumw.message(1, (pw) => writeNumberPoint(pw, dp));
									}
									if (metric.sum!.aggregationTemporality) {
										sumw.tag(2, 0);
										sumw.varint(metric.sum!.aggregationTemporality);
									}
									if (metric.sum!.isMonotonic) {
										sumw.tag(3, 0);
										sumw.varint(1);
									}
								});
							} else if (metric.histogram) {
								mw.message(9, (hw) => {
									for (const dp of metric.histogram!.dataPoints ?? []) {
										hw.message(1, (pw) => writeHistogramPoint(pw, dp, packed));
									}
									if (metric.histogram!.aggregationTemporality) {
										hw.tag(2, 0);
										hw.varint(metric.histogram!.aggregationTemporality);
									}
								});
							}
						});
					}
				});
			}
		});
	}
	return w.finish();
}

// Golden uncompressed ExportTraceServiceRequest matching cuenv's
// opentelemetry-otlp 0.33.1 (http-proto, no gzip-http) wire shape.
export function buildCuenvTraceFixture(nowMs: number): {
	bytes: Uint8Array;
	traceId: string;
	spanId: string;
} {
	const traceId = "4bf92f3577b34da6a3ce929d0e0e4736";
	const spanId = "00f067aa0ba902b7";
	const startNs = BigInt(nowMs - 150) * 1_000_000n;
	const endNs = startNs + 42_500_125n;
	const bytes = encodeOtlpTracesProto({
		resourceSpans: [
			{
				resource: {
					attributes: [
						{ key: "service.name", value: { stringValue: "cuenv" } },
						{ key: "service.version", value: { stringValue: "0.94.0" } },
						{ key: "service.instance.id", value: { stringValue: "laptop-host-id" } },
						{ key: "deployment.environment.name", value: { stringValue: "production" } },
					],
				},
				scopeSpans: [
					{
						scope: { name: "cuenv.cli" },
						spans: [
							{
								traceId,
								spanId,
								name: "cuenv.task.run",
								kind: 1,
								startTimeUnixNano: startNs,
								endTimeUnixNano: endNs,
								attributes: [
									{ key: "cuenv.exit_code", value: { intValue: 0n } },
									{ key: "cuenv.cached", value: { boolValue: true } },
									{ key: "user_agent.original", value: { stringValue: "cuenv/0.94.0" } },
									{ key: "user.email", value: { stringValue: "jane.doe@example.com" } },
								],
								status: { code: 1 },
							},
						],
					},
				],
			},
		],
	});
	return { bytes, traceId, spanId };
}

// Realistic Cloudflare Workers native OTLP/JSON export fixture matching
// documented resource and span attribute names.
export function buildCloudflareOtlpFixture(
	nowMs: number,
	options: {
		serviceName?: string;
		traceId?: string;
		spanId?: string;
		email?: string;
		clientIp?: string;
		cookie?: string;
		secret?: string;
	} = {},
) {
	const serviceName = options.serviceName ?? "star-catcher";
	const traceId = options.traceId ?? "11112222333344445555666677778888";
	const spanId = options.spanId ?? "aaaabbbbccccdddd";
	const email = options.email ?? "jane.doe@example.com";
	const clientIp = options.clientIp ?? "203.0.113.77";
	const cookie = options.cookie ?? "s3cr3t-session-cookie";
	const secret = options.secret ?? "SECRET_SQL_VALUE";
	const startNs = `${nowMs - 200}000000`;
	const endNs = `${nowMs - 125}000000`;
	const rayId = "0123456789abcdef0123456789abcdef";
	const invocationId = "fedcba9876543210fedcba9876543210";

	return {
		rayId,
		invocationId,
		payload: {
			resourceSpans: [
				{
					resource: {
						attributes: [
							{ key: "service.name", value: { stringValue: serviceName } },
							{ key: "cloud.provider", value: { stringValue: "cloudflare" } },
							{ key: "cloudflare.script_version.id", value: { stringValue: "0f9e8d7c-1111-4222-8333-444455556666" } },
							{ key: "faas.version", value: { stringValue: "fallback-ver" } },
							{ key: "deployment.environment.name", value: { stringValue: "staging" } },
						],
					},
					scopeSpans: [
						{
							scope: { name: "cloudflare.workers" },
							spans: [
								{
									traceId,
									spanId,
									name: "fetch GET /users/12345",
									kind: 3,
									startTimeUnixNano: startNs,
									endTimeUnixNano: endNs,
									status: { code: 2, message: `failed for ${email}` },
									attributes: [
										{ key: "http.request.method", value: { stringValue: "GET" } },
										{ key: "http.response.status_code", value: { intValue: "502" } },
										{ key: "url.scheme", value: { stringValue: "https" } },
										{ key: "url.full", value: { stringValue: `https://api.github.com/repos/12345/stars?token=${secret}` } },
										{ key: "network.protocol.name", value: { stringValue: "http" } },
										{ key: "network.protocol.version", value: { stringValue: "2" } },
										{ key: "cloud.provider", value: { stringValue: "cloudflare" } },
										{ key: "cloud.platform", value: { stringValue: "cloudflare_workers" } },
										{ key: "faas.trigger", value: { stringValue: "http" } },
										{ key: "faas.invocation_id", value: { stringValue: invocationId } },
										{ key: "cloudflare.ray_id", value: { stringValue: rayId } },
										{ key: "cloudflare.outcome", value: { stringValue: "exception" } },
										{ key: "cloudflare.binding.type", value: { stringValue: "fetch" } },
										{ key: "db.system", value: { stringValue: "d1" } },
										{ key: "rpc.system", value: { stringValue: "workers_rpc" } },
										{ key: "rpc.service", value: { stringValue: "collector" } },
										{ key: "rpc.method", value: { stringValue: "send" } },
										// Must ALL be dropped by CF_ALLOWED_SPAN_ATTRS:
										{ key: "http.request.header.cf-connecting-ip", value: { stringValue: clientIp } },
										{ key: "http.request.header.x-forwarded-for", value: { stringValue: clientIp } },
										{ key: "http.request.header.referer", value: { stringValue: `https://priv.test/?email=${email}` } },
										{ key: "http.request.header.cookie", value: { stringValue: `sid=${cookie}` } },
										{ key: "db.statement", value: { stringValue: `SELECT * FROM users WHERE email = '${email}' AND secret = '${secret}'` } },
										{ key: "kv.key", value: { stringValue: `session:${cookie}` } },
										{ key: "r2.key", value: { stringValue: `uploads/${email}/doc.pdf` } },
										{ key: "url.query", value: { stringValue: `token=${secret}` } },
										{ key: "client.address", value: { stringValue: clientIp } },
										{ key: "network.peer.address", value: { stringValue: clientIp } },
										{ key: "net.peer.ip", value: { stringValue: clientIp } },
										{ key: "user_agent.original", value: { stringValue: `Mozilla/5.0 ${email}` } },
									],
									events: [
										{
											name: "exception",
											timeUnixNano: endNs,
											attributes: [
												{ key: "exception.type", value: { stringValue: "SyntaxError" } },
												{ key: "exception.message", value: { stringValue: `bad json for ${email} cookie=${cookie}` } },
												{ key: "exception.stacktrace", value: { stringValue: `SECRET_STACK ${secret}` } },
												{ key: "db.statement", value: { stringValue: `SELECT ${secret}` } },
											],
										},
									],
								},
							],
						},
					],
				},
			],
		},
	};
}
