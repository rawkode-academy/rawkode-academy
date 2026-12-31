import { beforeAll, expect, test } from "bun:test";
import { exportJWK, generateKeyPair, SignJWT, type JWK } from "jose";
import { audience, type Issuer } from "../src/auth";
import { ingestOtlp, type Env } from "../src/collector";
import { Reject } from "../src/envelope";
import { metricRows, spanRows } from "../src/otlp";
import { decodeOtlpMetricsProto, decodeOtlpTracesProto } from "../src/otlp-proto";
import {
	buildCuenvTraceFixture,
	encodeOtlpMetricsProto,
	encodeOtlpTracesProto,
} from "./otlp-proto-encoder";

const issuer = "https://forge.test";
const subject = "tartan-telemetry";
let signingKey: CryptoKey;
let jwk: JWK;

beforeAll(async () => {
	const pair = await generateKeyPair("ES256");
	signingKey = pair.privateKey;
	jwk = { ...(await exportJWK(pair.publicKey)), kid: "k1", alg: "ES256" };
});

async function signOidc(): Promise<string> {
	const now = Math.floor(Date.now() / 1000);
	return new SignJWT({})
		.setProtectedHeader({ alg: "ES256", kid: "k1" })
		.setIssuer(issuer)
		.setSubject(subject)
		.setAudience(audience)
		.setIssuedAt(now)
		.setExpirationTime(now + 600)
		.sign(signingKey);
}

function setup() {
	const metrics: any[] = [];
	const spans: any[] = [];
	const issuers: Issuer[] = [
		{ issuer, project: "tartan", subjects: [subject], keys: { keys: [jwk] } },
	];
	const env: Env = {
		QUOTA: { limit: async () => ({ success: true }) },
		METRICS: { send: async (batch) => void metrics.push(...batch.map((r) => r.value)) },
		SPANS: { send: async (batch) => void spans.push(...batch.map((r) => r.value)) },
		OTLP_ISSUERS: issuers,
	};
	return { metrics, spans, env };
}

test("differential parity: packed and unpacked histograms, sfixed64 as_int, negative AnyValue int64, and point_id", async () => {
	const now = Date.now();
	const startNs = BigInt(now - 60_000) * 1_000_000n;
	const endNs = BigInt(now) * 1_000_000n;

	const jsonBody = {
		resourceMetrics: [
			{
				resource: {
					attributes: [
						{ key: "service.name", value: { stringValue: "tartan-gateway" } },
						{ key: "service.version", value: { stringValue: "1.2.3" } },
						{ key: "deployment.environment.name", value: { stringValue: "production" } },
					],
				},
				scopeMetrics: [
					{
						scope: { name: "tartan.meter" },
						metrics: [
							{
								name: "tartan.balance",
								unit: "1",
								sum: {
									aggregationTemporality: 2,
									isMonotonic: false,
									dataPoints: [
										{
											startTimeUnixNano: startNs.toString(),
											timeUnixNano: endNs.toString(),
											asInt: "-9007199254740993",
											attributes: [
												{ key: "neg", value: { intValue: "-42" } },
												{ key: "flag", value: { boolValue: false } },
												{ key: "ratio", value: { doubleValue: 0.25 } },
												{ key: "raw", value: { bytesValue: "AQID" } },
												{ key: "arr", value: { arrayValue: { values: [{ intValue: "-7" }] } } },
												{ key: "map", value: { kvlistValue: { values: [{ key: "k", value: { stringValue: "v" } }] } } },
											],
										},
										{
											// Empty attributes array in JSON must match omitted attributes in proto3.
											startTimeUnixNano: startNs.toString(),
											timeUnixNano: endNs.toString(),
											asDouble: 3.5,
											attributes: [],
										},
									],
								},
							},
							{
								name: "http.server.request.duration",
								unit: "s",
								histogram: {
									aggregationTemporality: 1,
									dataPoints: [
										{
											startTimeUnixNano: startNs.toString(),
											timeUnixNano: endNs.toString(),
											count: "5",
											sum: 1.25,
											min: 0.1,
											max: 0.5,
											explicitBounds: [0.1, 0.5],
											bucketCounts: ["1", "3", "1"],
										},
									],
								},
							},
							{
								name: "zero.hist",
								unit: "1",
								histogram: {
									aggregationTemporality: 2,
									dataPoints: [
										{
											timeUnixNano: endNs.toString(),
											count: "0",
										},
									],
								},
							},
						],
					},
				],
			},
		],
	};

	const protoInput = {
		resourceMetrics: [
			{
				resource: {
					attributes: [
						{ key: "service.name", value: { stringValue: "tartan-gateway" } },
						{ key: "service.version", value: { stringValue: "1.2.3" } },
						{ key: "deployment.environment.name", value: { stringValue: "production" } },
					],
				},
				scopeMetrics: [
					{
						scope: { name: "tartan.meter" },
						metrics: [
							{
								name: "tartan.balance",
								unit: "1",
								sum: {
									aggregationTemporality: 2,
									isMonotonic: false,
									dataPoints: [
										{
											startTimeUnixNano: startNs,
											timeUnixNano: endNs,
											asInt: -9007199254740993n,
											attributes: [
												{ key: "neg", value: { intValue: -42n } },
												{ key: "flag", value: { boolValue: false } },
												{ key: "ratio", value: { doubleValue: 0.25 } },
												{ key: "raw", value: { bytesValue: new Uint8Array([1, 2, 3]) } },
												{ key: "arr", value: { arrayValue: { values: [{ intValue: -7n }] } } },
												{ key: "map", value: { kvlistValue: { values: [{ key: "k", value: { stringValue: "v" } }] } } },
											],
										},
										{
											startTimeUnixNano: startNs,
											timeUnixNano: endNs,
											asDouble: 3.5,
										},
									],
								},
							},
							{
								name: "http.server.request.duration",
								unit: "s",
								histogram: {
									aggregationTemporality: 1,
									dataPoints: [
										{
											startTimeUnixNano: startNs,
											timeUnixNano: endNs,
											count: 5n,
											sum: 1.25,
											min: 0.1,
											max: 0.5,
											explicitBounds: [0.1, 0.5],
											bucketCounts: [1n, 3n, 1n],
										},
									],
								},
							},
							{
								name: "zero.hist",
								unit: "1",
								histogram: {
									aggregationTemporality: 2,
									dataPoints: [{ timeUnixNano: endNs, count: 0n }],
								},
							},
						],
					},
				],
			},
		],
	};

	const packedBytes = encodeOtlpMetricsProto(protoInput, { packed: true });
	const unpackedBytes = encodeOtlpMetricsProto(protoInput, { packed: false });

	const decodedPacked = decodeOtlpMetricsProto(packedBytes, 10_000);
	const decodedUnpacked = decodeOtlpMetricsProto(unpackedBytes, 10_000);

	// Verify canonical decimal string emission for 64-bit integer fields.
	const sumDp0 = (decodedPacked as any).resourceMetrics[0].scopeMetrics[0].metrics[0].sum.dataPoints[0];
	expect(typeof sumDp0.asInt).toBe("string");
	expect(sumDp0.asInt).toBe("-9007199254740993");
	expect(typeof sumDp0.attributes[0].value.intValue).toBe("string");
	expect(sumDp0.attributes[0].value.intValue).toBe("-42");
	const sumDp1 = (decodedPacked as any).resourceMetrics[0].scopeMetrics[0].metrics[0].sum.dataPoints[1];
	expect("attributes" in sumDp1).toBe(false);
	const histDp = (decodedPacked as any).resourceMetrics[0].scopeMetrics[0].metrics[1].histogram.dataPoints[0];
	expect(typeof histDp.count).toBe("string");
	expect(histDp.bucketCounts).toEqual(["1", "3", "1"]);
	expect(histDp.explicitBounds).toEqual([0.1, 0.5]);

	const jsonRows = await metricRows(jsonBody, "tartan", now);
	const packedRows = await metricRows(decodedPacked, "tartan", now);
	const unpackedRows = await metricRows(decodedUnpacked, "tartan", now);

	expect(packedRows).toEqual(jsonRows);
	expect(unpackedRows).toEqual(jsonRows);
	expect(packedRows.rows[3]!.count).toBe("0");
});

test("differential parity: BigInt span duration_ms matches across JSON and proto3", () => {
	const now = Date.now();
	const startNs = BigInt(now - 500) * 1_000_000n + 100n;
	const endNs = startNs + 500n; // 0.0005 ms — would collapse to 0 under IEEE-754 float subtraction!
	const traceId = "abcdef0123456789abcdef0123456789";
	const spanId = "0123456789abcdef";
	const parentSpanId = "fedcba9876543210";

	const jsonRes = spanRows(
		{
			resourceSpans: [
				{
					resource: { attributes: [{ key: "service.name", value: { stringValue: "svc" } }] },
					scopeSpans: [
						{
							spans: [
								{
									traceId,
									spanId,
									parentSpanId,
									name: "sub-us",
									kind: 2,
									startTimeUnixNano: startNs.toString(),
									endTimeUnixNano: endNs.toString(),
									status: { code: 1, message: "ok" },
								},
							],
						},
					],
				},
			],
		},
		"tartan",
		now,
	);
	const protoBytes = encodeOtlpTracesProto({
		resourceSpans: [
			{
				resource: { attributes: [{ key: "service.name", value: { stringValue: "svc" } }] },
				scopeSpans: [
					{
						spans: [
							{
								traceId,
								spanId,
								parentSpanId,
								name: "sub-us",
								kind: 2,
								startTimeUnixNano: startNs,
								endTimeUnixNano: endNs,
								status: { code: 1, message: "ok" },
							},
						],
					},
				],
			},
		],
	});
	const protoRes = spanRows(decodeOtlpTracesProto(protoBytes, 2_000), "tartan", now);
	expect(protoRes).toEqual(jsonRes);
	expect(protoRes.rows[0]!.duration_ms).toBe("0.0005");
});

test("accepts uncompressed cuenv protobuf and gzipped protobuf returning empty application/x-protobuf on 200", async () => {
	const { spans, env } = setup();
	const token = await signOidc();
	const fixture = buildCuenvTraceFixture(Date.now());

	const rawRes = await ingestOtlp(
		new Request("https://telemetry.rawkode.tools/v1/traces", {
			method: "POST",
			headers: {
				authorization: `Bearer ${token}`,
				"content-type": "application/x-protobuf",
			},
			body: fixture.bytes,
		}),
		env,
	);
	expect(rawRes.status).toBe(200);
	expect(rawRes.headers.get("content-type")).toBe("application/x-protobuf");
	expect(new Uint8Array(await rawRes.arrayBuffer()).byteLength).toBe(0);
	expect(spans).toHaveLength(1);
	expect(spans[0]).toMatchObject({
		trace_id: fixture.traceId,
		span_id: fixture.spanId,
		duration_ms: "42.500125",
		status: "ok",
	});

	const gzRes = await ingestOtlp(
		new Request("https://telemetry.rawkode.tools/v1/traces", {
			method: "POST",
			headers: {
				authorization: `Bearer ${token}`,
				"content-type": "application/x-protobuf",
				"content-encoding": "gzip",
			},
			body: Bun.gzipSync(Buffer.from(fixture.bytes)),
		}),
		env,
	);
	expect(gzRes.status).toBe(200);
	expect(gzRes.headers.get("content-type")).toBe("application/x-protobuf");
	expect(new Uint8Array(await gzRes.arrayBuffer()).byteLength).toBe(0);
	expect(spans).toHaveLength(2);
});

test("rejects malformed proto3 wire inputs with 400 and drops all-zero trace/span IDs", () => {
	const expectBad = (bytes: Uint8Array, fn = decodeOtlpTracesProto) => {
		try {
			fn(bytes, 100);
			throw new Error("expected Reject(400)");
		} catch (e) {
			expect(e).toBeInstanceOf(Reject);
			expect((e as Reject).status).toBe(400);
		}
	};

	// Field number 0 (tag 0x00 and 0x02).
	expectBad(new Uint8Array([0x00]));
	expectBad(new Uint8Array([0x02, 0x00]));
	// Deprecated group and invalid wire types (3, 4, 6, 7) on field 1.
	expectBad(new Uint8Array([(1 << 3) | 3]));
	expectBad(new Uint8Array([(1 << 3) | 4]));
	expectBad(new Uint8Array([(1 << 3) | 6]));
	expectBad(new Uint8Array([(1 << 3) | 7]));
	// Truncated varint.
	expectBad(new Uint8Array([0x8a, 0x80]));
	// 10th-byte varint overflow (byte > 0x01).
	const overflowVarint = new Uint8Array([
		0x18, // field 3, wireType 0 inside AnyValue — test at root tag and inside int64
		0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x02,
	]);
	expectBad(new Uint8Array([0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x02]));
	expectBad(overflowVarint);
	// Truncated length-delimited field and huge length.
	expectBad(new Uint8Array([0x0a, 0x05, 0x01, 0x02]));
	expectBad(new Uint8Array([0x0a, 0xff, 0xff, 0x0f]));
	// Truncated fixed64 timestamp inside Span.
	expectBad(new Uint8Array([0x0a, 0x0a, 0x12, 0x08, 0x12, 0x06, 0x39, 0x01, 0x02, 0x03]));
	// Invalid UTF-8 in Span.name.
	expectBad(
		encodeOtlpTracesProto({
			resourceSpans: [
				{
					scopeSpans: [
						{ spans: [{ name: "ok" }] },
					],
				},
			],
		}).map((b, i, arr) => (b === 0x6f && arr[i + 1] === 0x6b ? 0xff : b)),
	);
	// Packed bucket_counts with length % 8 !== 0.
	const badPacked = new Uint8Array([
		0x0a, 0x0c, // ResourceMetrics (len 12)
		0x12, 0x0a, // ScopeMetrics (len 10)
		0x12, 0x08, // Metric (len 8)
		0x4a, 0x06, // Histogram (field 9, len 6)
		0x0a, 0x04, // HistogramDataPoint (field 1, len 4)
		0x32, 0x02, 0x01, 0x02, // bucket_counts (field 6, wire 2, len 2 != %8)
	]);
	expectBad(badPacked, decodeOtlpMetricsProto);

	// Depth > 16 nested ArrayValue inside Span attribute.
	let nested: any = { stringValue: "leaf" };
	for (let i = 0; i < 18; i++) nested = { arrayValue: { values: [nested] } };
	const deepBytes = encodeOtlpTracesProto({
		resourceSpans: [
			{ scopeSpans: [{ spans: [{ attributes: [{ key: "d", value: nested }] }] }] },
		],
	});
	expectBad(deepBytes);

	// All-zero trace_id and span_id are dropped.
	const zeroBytes = encodeOtlpTracesProto({
		resourceSpans: [
			{
				scopeSpans: [
					{
						spans: [
							{
								traceId: "0".repeat(32),
								spanId: "1".repeat(16),
								startTimeUnixNano: BigInt(Date.now()) * 1_000_000n,
								endTimeUnixNano: BigInt(Date.now()) * 1_000_000n,
							},
							{
								traceId: "1".repeat(32),
								spanId: "0".repeat(16),
								startTimeUnixNano: BigInt(Date.now()) * 1_000_000n,
								endTimeUnixNano: BigInt(Date.now()) * 1_000_000n,
							},
						],
					},
				],
			},
		],
	});
	const res = spanRows(decodeOtlpTracesProto(zeroBytes, 10), "tartan", Date.now());
	expect(res.rows).toHaveLength(0);
	expect(res.dropped).toBe(2);
});

test("enforces numeric batch caps (10,000 metric points and 2,000 spans) with 413 in JSON and proto3", async () => {
	const { metrics, spans, env } = setup();
	const token = await signOidc();
	const nowNs = `${Date.now()}000000`;

	const makePoints = (n: number) =>
		Array.from({ length: n }, () => ({ timeUnixNano: nowNs, asDouble: 1 }));
	const metricsProto10001 = encodeOtlpMetricsProto({
		resourceMetrics: [
			{ scopeMetrics: [{ metrics: [{ name: "m", gauge: { dataPoints: makePoints(10_001) } }] }] },
		],
	});
	const metricsRes = await ingestOtlp(
		new Request("https://telemetry.rawkode.tools/v1/metrics", {
			method: "POST",
			headers: { authorization: `Bearer ${token}`, "content-type": "application/x-protobuf" },
			body: metricsProto10001,
		}),
		env,
	);
	expect(metricsRes.status).toBe(413);
	expect(metrics).toHaveLength(0);

	// 10,000 exact succeeds via JSON.
	const metricsJson10000 = {
		resourceMetrics: [
			{ scopeMetrics: [{ metrics: [{ name: "m", gauge: { dataPoints: makePoints(10_000) } }] }] },
		],
	};
	expect(
		(
			await ingestOtlp(
				new Request("https://telemetry.rawkode.tools/v1/metrics", {
					method: "POST",
					headers: { authorization: `Bearer ${token}`, "content-type": "application/json" },
					body: JSON.stringify(metricsJson10000),
				}),
				env,
			)
		).status,
	).toBe(200);
	expect(metrics).toHaveLength(10_000);

	const makeSpans = (n: number) =>
		Array.from({ length: n }, (_, i) => ({
			traceId: "1".repeat(32),
			spanId: (i + 1).toString(16).padStart(16, "0"),
			startTimeUnixNano: nowNs,
			endTimeUnixNano: nowNs,
		}));
	const spansProto2001 = encodeOtlpTracesProto({
		resourceSpans: [{ scopeSpans: [{ spans: makeSpans(2_001) }] }],
	});
	const spansRes = await ingestOtlp(
		new Request("https://telemetry.rawkode.tools/v1/traces", {
			method: "POST",
			headers: { authorization: `Bearer ${token}`, "content-type": "application/x-protobuf" },
			body: spansProto2001,
		}),
		env,
	);
	expect(spansRes.status).toBe(413);
	expect(spans).toHaveLength(0);

	const spansJson2000 = { resourceSpans: [{ scopeSpans: [{ spans: makeSpans(2_000) }] }] };
	expect(
		(
			await ingestOtlp(
				new Request("https://telemetry.rawkode.tools/v1/traces", {
					method: "POST",
					headers: { authorization: `Bearer ${token}`, "content-type": "application/json" },
					body: JSON.stringify(spansJson2000),
				}),
				env,
			)
		).status,
	).toBe(200);
	expect(spans).toHaveLength(2_000);
});

function encodeVarint(n: number): number[] {
	const out: number[] = [];
	let v = n;
	while (v >= 0x80) {
		out.push((v & 0x7f) | 0x80);
		v >>>= 7;
	}
	out.push(v);
	return out;
}

function wrapField(fieldNumber: number, payload: Uint8Array): Uint8Array {
	const header = new Uint8Array([(fieldNumber << 3) | 2, ...encodeVarint(payload.byteLength)]);
	const out = new Uint8Array(header.byteLength + payload.byteLength);
	out.set(header, 0);
	out.set(payload, header.byteLength);
	return out;
}

function buildEmptyAttrTraceFlood(spanCount: number, attrsPerSpan: number): Uint8Array {
	const rawAttrs = new Uint8Array(attrsPerSpan * 2);
	for (let i = 0; i < attrsPerSpan; i++) rawAttrs[i * 2] = 0x4a; // field 9 (attributes), wire 2, len 0
	const span = wrapField(2, rawAttrs);
	const spans = new Uint8Array(span.byteLength * spanCount);
	for (let i = 0; i < spanCount; i++) spans.set(span, i * span.byteLength);
	return wrapField(1, wrapField(2, spans));
}

function buildEmptyAttrMetricFlood(attrsPerPoint: number): Uint8Array {
	const rawAttrs = new Uint8Array(attrsPerPoint * 2);
	for (let i = 0; i < attrsPerPoint; i++) rawAttrs[i * 2] = 0x3a; // field 7 (attributes), wire 2, len 0
	const point = wrapField(1, rawAttrs);
	return wrapField(1, wrapField(2, wrapField(2, wrapField(5, point))));
}

test("rejects pathological empty KeyValue and empty ResourceSpans floods with 413 in under 20ms", () => {
	// 256 KiB public trace (125k empty attributes on 1 span).
	const traceFlood = buildEmptyAttrTraceFlood(1, 125_000);
	expect(traceFlood.byteLength).toBeGreaterThan(250_000);
	const t0 = performance.now();
	try {
		decodeOtlpTracesProto(traceFlood, 64);
		throw new Error("expected Reject(413)");
	} catch (e) {
		expect(e).toBeInstanceOf(Reject);
		expect((e as Reject).status).toBe(413);
	}
	expect(performance.now() - t0).toBeLessThan(20);

	// 1 MiB OIDC metric (500k empty attributes on 1 data point).
	const metricFlood = buildEmptyAttrMetricFlood(500_000);
	expect(metricFlood.byteLength).toBeGreaterThan(1_000_000);
	const t1 = performance.now();
	try {
		decodeOtlpMetricsProto(metricFlood, 10_000);
		throw new Error("expected Reject(413)");
	} catch (e) {
		expect(e).toBeInstanceOf(Reject);
		expect((e as Reject).status).toBe(413);
	}
	expect(performance.now() - t1).toBeLessThan(20);

	// Distributed empty attributes across multiple spans exceeding public maxEntries (4,096).
	const distFlood = buildEmptyAttrTraceFlood(10, 500);
	const t2 = performance.now();
	try {
		decodeOtlpTracesProto(distFlood, 64);
		throw new Error("expected Reject(413)");
	} catch (e) {
		expect(e).toBeInstanceOf(Reject);
		expect((e as Reject).status).toBe(413);
	}
	expect(performance.now() - t2).toBeLessThan(20);

	// Empty ResourceSpans (0a 00) flood exceeding public maxEntries (4,096).
	const rsFlood = new Uint8Array(10_000 * 2);
	for (let i = 0; i < 10_000; i++) rsFlood[i * 2] = 0x0a;
	const t3 = performance.now();
	try {
		decodeOtlpTracesProto(rsFlood, 64);
		throw new Error("expected Reject(413)");
	} catch (e) {
		expect(e).toBeInstanceOf(Reject);
		expect((e as Reject).status).toBe(413);
	}
	expect(performance.now() - t3).toBeLessThan(20);
});

function repeatBytes(pattern: readonly number[], count: number): Uint8Array {
	const out = new Uint8Array(pattern.length * count);
	for (let i = 0; i < count; i++) out.set(pattern, i * pattern.length);
	return out;
}

function expectProto413Fast(
	bytes: Uint8Array,
	fn: (b: Uint8Array, max: number) => unknown,
	max: number,
	label: string,
	maxMs = 20,
): void {
	const t0 = performance.now();
	try {
		fn(bytes, max);
		throw new Error(`expected Reject(413) for ${label}`);
	} catch (e) {
		expect(e).toBeInstanceOf(Reject);
		expect((e as Reject).status).toBe(413);
	}
	expect(performance.now() - t0).toBeLessThan(maxMs);
}

test("rejects repeated singular embedded submessage merge floods with 413 in under 20ms", () => {
	const n = 5_000;
	const traceCases: Array<[string, Uint8Array]> = [
		["ResourceSpans.resource", wrapField(1, repeatBytes([0x0a, 0x00], n))],
		["ScopeSpans.scope", wrapField(1, wrapField(2, repeatBytes([0x0a, 0x00], n)))],
		["Span.status", wrapField(1, wrapField(2, wrapField(2, repeatBytes([0x7a, 0x00], n))))],
		[
			"KeyValue.value",
			wrapField(1, wrapField(2, wrapField(2, wrapField(9, repeatBytes([0x12, 0x00], n))))),
		],
		[
			"AnyValue.arrayValue",
			wrapField(
				1,
				wrapField(2, wrapField(2, wrapField(9, wrapField(2, repeatBytes([0x2a, 0x00], n))))),
			),
		],
		[
			"AnyValue.arrayValue+kvlistValue",
			wrapField(
				1,
				wrapField(
					2,
					wrapField(2, wrapField(9, wrapField(2, repeatBytes([0x2a, 0x00, 0x32, 0x00], n / 2)))),
				),
			),
		],
	];
	for (const [label, bytes] of traceCases) {
		expectProto413Fast(bytes, decodeOtlpTracesProto, 64, label);
	}

	const metricCases: Array<[string, Uint8Array]> = [
		["ResourceMetrics.resource", wrapField(1, repeatBytes([0x0a, 0x00], n))],
		["ScopeMetrics.scope", wrapField(1, wrapField(2, repeatBytes([0x0a, 0x00], n)))],
		["Metric.gauge", wrapField(1, wrapField(2, wrapField(2, repeatBytes([0x2a, 0x00], n))))],
		["Metric.sum", wrapField(1, wrapField(2, wrapField(2, repeatBytes([0x3a, 0x00], n))))],
		["Metric.histogram", wrapField(1, wrapField(2, wrapField(2, repeatBytes([0x4a, 0x00], n))))],
		[
			"Metric.gauge+sum+histogram",
			wrapField(
				1,
				wrapField(2, wrapField(2, repeatBytes([0x2a, 0x00, 0x3a, 0x00, 0x4a, 0x00], Math.ceil(n / 3)))),
			),
		],
		[
			"Metric.exponential_histogram+summary",
			wrapField(1, wrapField(2, wrapField(2, repeatBytes([0x52, 0x00, 0x5a, 0x00], n / 2)))),
		],
	];
	for (const [label, bytes] of metricCases) {
		expectProto413Fast(bytes, decodeOtlpMetricsProto, 64, label);
	}
});

test("accepts exact-cap 2,000 x 32-attribute OIDC trace batch with status while still rejecting floods", () => {
	const now = Date.now();
	const startNs = BigInt(now - 1_000) * 1_000_000n;
	const endNs = BigInt(now) * 1_000_000n;
	const spanAttrs = Array.from({ length: 32 }, (_, i) => ({
		key: `k${i}`,
		value: { stringValue: `v${i}` },
	}));
	const makeSpans = (count: number) =>
		Array.from({ length: count }, (_, i) => ({
			traceId: "1".repeat(32),
			spanId: (i + 1).toString(16).padStart(16, "0"),
			name: "op",
			startTimeUnixNano: startNs,
			endTimeUnixNano: endNs,
			attributes: spanAttrs,
			status: { code: 1 },
		}));
	const payload = (count: number) =>
		encodeOtlpTracesProto({
			resourceSpans: [
				{
					resource: {
						attributes: [
							{ key: "service.name", value: { stringValue: "tartan-gateway" } },
							{ key: "service.version", value: { stringValue: "1.2.3" } },
							{ key: "service.instance.id", value: { stringValue: "m1" } },
							{ key: "deployment.environment.name", value: { stringValue: "production" } },
						],
					},
					scopeSpans: [
						{
							scope: { name: "exact-cap" },
							spans: makeSpans(count),
						},
					],
				},
			],
		});

	const decoded = decodeOtlpTracesProto(payload(2_000), 2_000);
	const result = spanRows(decoded, "tartan", now, { mode: "oidc", maxSpans: 2_000 });
	expect(result.rows).toHaveLength(2_000);
	expect(Object.keys(JSON.parse(result.rows[0]!.attributes))).toHaveLength(32);

	expectProto413Fast(payload(2_001), decodeOtlpTracesProto, 2_000, "2001 spans", 200);
	expectProto413Fast(
		wrapField(1, wrapField(2, wrapField(2, repeatBytes([0x7a, 0x00], 66_000)))),
		decodeOtlpTracesProto,
		2_000,
		"OIDC Span.status merge flood",
		150,
	);
});
