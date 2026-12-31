import { expect, spyOn, test } from "bun:test";
import fc from "fast-check";
import { normalizeDebugId, templatePath } from "@rawkodeacademy/worker-telemetry/scrub";
import { ingest, ingestOtlp, type Env } from "../src/collector";
import { cfSpanRows, metricRows, spanRows } from "../src/otlp";
import { decodeOtlpMetricsProto, decodeOtlpTracesProto } from "../src/otlp-proto";
import { errorRow, logRow, normalizeRelease } from "../src/rows";
import { encodeOtlpMetricsProto, encodeOtlpTracesProto } from "./otlp-proto-encoder";

const SEED = 20261231;
const NUM_RUNS = 200;
console.info(`properties.test.ts fast-check seed=${SEED} numRuns=${NUM_RUNS}`);

const ERROR_COLUMNS = [
	"event_id", "project", "environment", "release", "platform", "level", "handled",
	"occurred_at", "received_at", "exception_type", "exception_value", "fingerprint",
	"trace_id", "span_id", "service", "http_status", "method", "url_path", "frames",
].sort();

const LOG_COLUMNS = [
	"log_id", "project", "environment", "release", "level", "logged_at",
	"received_at", "message", "trace_id", "attributes",
].sort();

const METRIC_COLUMNS = [
	"point_id", "project", "service", "instance", "environment", "release",
	"metric", "kind", "unit", "temporality", "started_at", "observed_at",
	"received_at", "value", "count", "total", "min", "max", "bounds",
	"buckets", "attributes",
].sort();

const SPAN_COLUMNS = [
	"trace_id", "span_id", "parent_span_id", "project", "service", "instance",
	"environment", "release", "name", "kind", "started_at", "received_at",
	"duration_ms", "status", "status_message", "attributes", "events",
].sort();

const ALLOWED_PLATFORMS = new Set(["javascript", "rust", "native", "node", "python", "go", "other"]);
const HEX32 = fc.stringMatching(/^[0-9a-fA-F]{32}$/).filter((s) => !/^0+$/.test(s));

const SEEDED_PII = [
	"alice.smith@example.com",
	"198.51.100.42",
	"2001:db8:85a3:0:0:8a2e:370:7334",
	"eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c",
	"ghp_abcdefghijklmnopqrstuvwxyz0123456789",
	"sk_live_abcdefghijklmnop",
	"AKIAABCDEFGHIJKLMNOP",
	"s3cr3t-session-cookie-val",
	"hunter2passphrase",
];

const SEEDED_PII_FORMAT = fc.constantFrom(
	SEEDED_PII[0]!,
	SEEDED_PII[1]!,
	SEEDED_PII[2]!,
	`jwt=${SEEDED_PII[3]!}`,
	SEEDED_PII[4]!,
	SEEDED_PII[5]!,
	SEEDED_PII[6]!,
	`cookie: sid=${SEEDED_PII[7]!}`,
	`password=${SEEDED_PII[8]!}`,
	`token=${SEEDED_PII[8]!}`,
	`"password=${SEEDED_PII[8]!}"`,
	`'token=${SEEDED_PII[8]!}'`,
	`api_key=${SEEDED_PII[8]!}`,
);

const NON_SENSITIVE_PREFIX = fc.oneof(
	fc.constantFrom("", "Error: ", "TypeError: ", "failed: ", "reason: ", "prefix:", "foo=bar:"),
	fc.tuple(fc.stringMatching(/^[A-Za-z]{1,12}$/), fc.constantFrom(": ", "=", ":")).map(
		([word, delim]) => `${word}${delim}`,
	),
);

test("property: ErrorRow and LogRow enforce strict column allowlists and frame constraints", async () => {
	const received = Date.now();
	await fc.assert(
		fc.asyncProperty(
			HEX32,
			fc.string({ maxLength: 80 }),
			fc.string({ maxLength: 80 }),
			fc.oneof(fc.integer({ min: -100, max: 1000 }), fc.double(), fc.string(), fc.constant(undefined)),
			fc.array(
				fc.record({
					filename: fc.string({ maxLength: 120 }),
					function: fc.string({ maxLength: 300 }),
					lineno: fc.oneof(fc.integer(), fc.constant(null)),
					colno: fc.oneof(fc.integer(), fc.constant(null)),
					in_app: fc.boolean(),
					instruction_addr: fc.constant("0x55c420"),
					vars: fc.constant({ token: "SECRET" }),
					debug_id: fc.string({ maxLength: 64 }),
				}),
				{ maxLength: 12 },
			),
			fc.dictionary(fc.string({ minLength: 1, maxLength: 16 }), fc.string({ maxLength: 32 }), { maxKeys: 6 }),
			fc.oneof(
				fc.constant("GET"),
				fc.constant({ toString: 1, valueOf: 2 }),
				fc.constant(123),
				fc.string({ maxLength: 16 }),
			),
			async (eventId, release, platform, statusCode, frames, extra, method) => {
				const row = await errorRow(
					{
						...extra,
						event_id: eventId,
						release,
						platform,
						request: { method },
						contexts: { response: { status_code: statusCode } },
						exception: { values: [{ type: "Err", value: "boom", stacktrace: { frames } }] },
					},
					"prop-proj",
					received,
				);
				expect(row).not.toBeNull();
				expect(Object.keys(row!).sort()).toEqual(ERROR_COLUMNS);
				expect(ALLOWED_PLATFORMS.has(row!.platform)).toBe(true);
				if (row!.http_status !== "") {
					const parsed = Number(row!.http_status);
					expect(Number.isInteger(parsed) && parsed >= 100 && parsed <= 599).toBe(true);
				}
				const parsedFrames = JSON.parse(row!.frames) as Array<Record<string, unknown>>;
				for (const frame of parsedFrames) {
					expect(typeof frame.fn).toBe("string");
					expect(/^[\x20-\x7e]{0,256}$/.test(frame.fn as string)).toBe(true);
					expect("instruction_addr" in frame).toBe(false);
					expect("vars" in frame).toBe(false);
				}

				const log = await logRow(
					{ ...extra, body: "hello", attributes: extra },
					"prop-proj",
					received,
				);
				expect(log).not.toBeNull();
				expect(Object.keys(log!).sort()).toEqual(LOG_COLUMNS);
			},
		),
		{ seed: SEED, numRuns: NUM_RUNS },
	);
});

test("property: templatePath strips hosts, queries, fragments, numeric/UUID/email segments", () => {
	const uuidArb = fc
		.tuple(
			fc.stringMatching(/^[0-9a-f]{8}$/),
			fc.stringMatching(/^[0-9a-f]{4}$/),
			fc.stringMatching(/^[0-9a-f]{4}$/),
			fc.stringMatching(/^[0-9a-f]{4}$/),
			fc.stringMatching(/^[0-9a-f]{12}$/),
		)
		.map((parts) => parts.join("-"));
	const safeSeg = fc.stringMatching(/^[a-z]{1,8}$/);
	fc.assert(
		fc.property(
			fc.stringMatching(/^[a-z]{3,10}\.example\.com$/),
			fc.array(fc.oneof(safeSeg, fc.integer({ min: 0, max: 999999 }).map(String), uuidArb, fc.constant("jane@example.com")), { minLength: 1, maxLength: 6 }),
			fc.stringMatching(/^[a-z0-9=&_-]{1,20}$/),
			fc.stringMatching(/^[a-z0-9_-]{1,12}$/),
			(host, segments, query, fragment) => {
				const url = `https://${host}/${segments.join("/")}?${query}#${fragment}`;
				const templated = templatePath(url);
				expect(templated.length).toBeLessThanOrEqual(256);
				expect(templated).not.toContain(host);
				expect(templated).not.toContain("?");
				expect(templated).not.toContain("#");
				expect(templated).not.toContain("jane@example.com");
				for (const part of templated.split("/")) {
					if (!part || part === ":id") continue;
					expect(/^\d+$/.test(part)).toBe(false);
					expect(/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(part)).toBe(false);
				}
			},
		),
		{ seed: SEED, numRuns: NUM_RUNS },
	);
});

test("property: seeded PII never survives rows or captured diagnostic logs", async () => {
	const env: Env = {
		ERRORS: { send: async () => {} },
		LOGS: { send: async () => {} },
		METRICS: { send: async () => {} },
		SPANS: { send: async () => {} },
		QUOTA: { limit: async () => ({ success: true }) },
	};
	const captured: string[] = [];
	const infoSpy = spyOn(console, "info").mockImplementation((msg) => {
		captured.push(String(msg));
	});
	const errorSpy = spyOn(console, "error").mockImplementation((msg) => {
		captured.push(String(msg));
	});
	try {
		await fc.assert(
			fc.asyncProperty(
				HEX32,
				NON_SENSITIVE_PREFIX,
				SEEDED_PII_FORMAT,
				fc.stringMatching(/^[a-z0-9 ]{0,24}$/),
				async (eventId, prefix, secret, noise) => {
					captured.length = 0;
					const text = `${prefix}${secret} ${noise} ${prefix}password=${SEEDED_PII[8]} ${prefix}cookie: sid=${SEEDED_PII[7]}`;
					const row = await errorRow(
						{
							event_id: eventId,
							message: text,
							exception: { values: [{ type: "Error", value: text }] },
							user: { email: SEEDED_PII[0], ip_address: SEEDED_PII[1] },
						},
						"pii-proj",
						Date.now(),
					);
					const log = await logRow({ body: text, attributes: { email: SEEDED_PII[0] } }, "pii-proj", Date.now());
					await ingest(
						new Request("https://telemetry.invalid/api/1/envelope/", {
							method: "POST",
							headers: { authorization: `Bearer ${secret}`, cookie: `sid=${SEEDED_PII[7]}` },
							body: text,
						}),
						env,
						"invalid project name",
					);
					await ingestOtlp(
						new Request("https://telemetry.rawkode.tools/v1/traces", {
							method: "POST",
							headers: { authorization: `Bearer ${secret}`, cookie: `sid=${SEEDED_PII[7]}` },
							body: text,
						}),
						env,
					);
					const haystack = JSON.stringify({ row, log, captured });
					for (const marker of SEEDED_PII) {
						expect(haystack).not.toContain(marker);
					}
				},
			),
			{ seed: SEED, numRuns: NUM_RUNS },
		);
	} finally {
		infoSpy.mockRestore();
		errorSpy.mockRestore();
	}
});

test("property: release and debug_id validators block traversal, control chars, and zero IDs", () => {
	const nasty = fc.oneof(
		fc.string({ maxLength: 80 }),
		fc.constantFrom("..", "../secret", "a..b", "a\\b", "a/b", "00000000-0000-0000-0000-000000000000", "----------------", "ABCDEF01-2345-6789-ABCD-EF0123456789\n"),
	);
	fc.assert(
		fc.property(nasty, (input) => {
			const rel = normalizeRelease(input);
			expect(rel).not.toContain("..");
			expect(rel).not.toContain("/");
			expect(rel).not.toContain("\\");
			expect(/[\x00-\x1f\x7f\s]/.test(rel)).toBe(false);

			const dbg = normalizeDebugId(input);
			if (dbg !== undefined) {
				expect(dbg).toBe(dbg.toLowerCase());
				expect(dbg).not.toContain("..");
				expect(dbg).not.toContain("/");
				expect(dbg).not.toContain("\\");
				expect(/[\x00-\x1f\x7f\s]/.test(dbg)).toBe(false);
				expect(/^0+$/.test(dbg.replace(/-/g, ""))).toBe(false);
			}
		}),
		{ seed: SEED, numRuns: NUM_RUNS },
	);
});

test("property: parseDebugImages and ASLR rel_addr obey half-open interval invariants", async () => {
	const validDebugId = "ABCDEF01-2345-6789-ABCD-EF0123456789";
	const received = Date.now();
	await fc.assert(
		fc.asyncProperty(
			HEX32,
			fc.bigInt({ min: 0n, max: 0xffffffffffff0000n }),
			fc.oneof(
				fc.integer({ min: 1, max: 0x100000 }),
				fc.integer({ min: -100, max: 0 }),
				fc.constant(16.5),
				fc.constant("0x100"),
				fc.constant("bad"),
			),
			fc.bigInt({ min: -0x100n, max: 0x100100n }),
			fc.oneof(
				fc.constant(validDebugId),
				fc.constant("00000000-0000-0000-0000-000000000000"),
				fc.constant("../evil"),
			),
			async (eventId, baseAddr, rawSize, delta, debugId) => {
				const instrAddr = baseAddr + delta;
				if (instrAddr < 0n || instrAddr > 0xffffffffffffffffn) return;
				const row = await errorRow(
					{
						event_id: eventId,
						platform: "rust",
						debug_meta: {
							images: [
								{
									debug_id: debugId,
									image_addr: `0x${baseAddr.toString(16)}`,
									image_size: rawSize,
								},
							],
						},
						exception: {
							values: [
								{
									type: "Panic",
									value: "boom",
									stacktrace: {
										frames: [
											{
												instruction_addr: `0x${instrAddr.toString(16)}`,
												abs_path: "/build/secret/app",
											},
										],
									},
								},
							],
						},
					},
					"aslr-proj",
					received,
				);
				expect(row).not.toBeNull();
				const [frame] = JSON.parse(row!.frames) as Array<Record<string, unknown>>;
				expect("instruction_addr" in frame!).toBe(false);
				const validSize =
					typeof rawSize === "number" && Number.isSafeInteger(rawSize) && rawSize > 0
						? BigInt(rawSize)
						: typeof rawSize === "string" && /^0x[0-9a-f]{1,16}$/i.test(rawSize) && BigInt(rawSize) > 0n
							? BigInt(rawSize)
							: null;
				const expectMatch =
					debugId === validDebugId && validSize !== null && delta >= 0n && delta < validSize;
				if (expectMatch) {
					expect(frame?.rel_addr).toBe(`0x${delta.toString(16)}`);
					expect(frame?.debug_id).toBe(validDebugId.toLowerCase());
				} else {
					expect(frame?.rel_addr).toBeUndefined();
				}
				if (frame?.rel_addr !== undefined) {
					expect(/^0x[0-9a-f]{1,16}$/.test(String(frame.rel_addr))).toBe(true);
					expect(typeof frame.debug_id).toBe("string");
				}
			},
		),
		{ seed: SEED, numRuns: NUM_RUNS },
	);
});

test("property: MetricRow and SpanRow (oidc, public, cf-otlp) enforce strict column allowlists and dedup idempotency", async () => {
	const received = Date.now();
	const startNs = BigInt(received - 1_000) * 1_000_000n;
	await fc.assert(
		fc.asyncProperty(
			HEX32,
			fc.stringMatching(/^[0-9a-f]{16}$/).filter((s) => !/^0+$/.test(s)),
			fc.string({ maxLength: 80 }),
			fc.integer({ min: 0, max: 500_000 }),
			fc.dictionary(fc.string({ minLength: 1, maxLength: 20 }), fc.string({ maxLength: 40 }), { maxKeys: 6 }),
			async (traceId, spanId, spanName, deltaNs, extraAttrs) => {
				const endNs = startNs + BigInt(deltaNs);
				const spanBody = {
					resourceSpans: [
						{
							resource: { attributes: [{ key: "service.name", value: { stringValue: "star-catcher" } }] },
							scopeSpans: [
								{
									spans: [
										{
											traceId,
											spanId,
											name: spanName,
											startTimeUnixNano: startNs.toString(),
											endTimeUnixNano: endNs.toString(),
											attributes: Object.entries(extraAttrs).map(([key, v]) => ({
												key,
												value: { stringValue: v },
											})),
										},
									],
								},
							],
						},
					],
				};
				const oidcA = spanRows(spanBody, "tartan", received, { mode: "oidc" });
				const oidcB = spanRows(spanBody, "tartan", received, { mode: "oidc" });
				const pub = spanRows(spanBody, "cuenv-cli", received, { mode: "public" });
				const cf = cfSpanRows(spanBody, { "star-catcher": "star-catcher" }, received);
				for (const r of [oidcA.rows[0]!, oidcB.rows[0]!, pub.rows[0]!, cf.rows[0]!]) {
					expect(Object.keys(r).sort()).toEqual(SPAN_COLUMNS);
				}
				expect(oidcA.rows[0]!.trace_id).toBe(oidcB.rows[0]!.trace_id);
				expect(oidcA.rows[0]!.span_id).toBe(oidcB.rows[0]!.span_id);
				expect(pub.rows[0]!.instance).toBe("");

				const metricBody = {
					resourceMetrics: [
						{
							resource: { attributes: [{ key: "service.name", value: { stringValue: "svc" } }] },
							scopeMetrics: [
								{
									metrics: [
										{
											name: "req.count",
											sum: {
												aggregationTemporality: 2,
												dataPoints: [{ timeUnixNano: endNs.toString(), asInt: "7" }],
											},
										},
									],
								},
							],
						},
					],
				};
				const mA = await metricRows(metricBody, "tartan", received);
				const mB = await metricRows(metricBody, "tartan", received);
				expect(Object.keys(mA.rows[0]!).sort()).toEqual(METRIC_COLUMNS);
				expect(mA.rows[0]!.point_id).toBe(mB.rows[0]!.point_id);
			},
		),
		{ seed: SEED, numRuns: NUM_RUNS },
	);
});

test("property: JSON and protobuf OTLP decoding yield identical rows, point_id, and BigInt duration_ms", async () => {
	const received = Date.now();
	const startNs = BigInt(received - 5_000) * 1_000_000n;
	await fc.assert(
		fc.asyncProperty(
			HEX32,
			fc.stringMatching(/^[0-9a-f]{16}$/).filter((s) => !/^0+$/.test(s)),
			fc.stringMatching(/^[A-Za-z0-9 _./:-]{1,40}$/),
			fc.bigInt({ min: 0n, max: 10_000_000_000n }),
			fc.bigInt({ min: -1_000_000_000_000n, max: 1_000_000_000_000n }),
			fc.bigInt({ min: -1000n, max: 1000n }),
			fc.boolean(),
			async (traceId, spanId, name, spanDelta, asInt, attrInt, packed) => {
				const endNs = startNs + spanDelta;
				const traceJson = {
					resourceSpans: [
						{
							resource: { attributes: [{ key: "service.name", value: { stringValue: "prop-svc" } }] },
							scopeSpans: [
								{
									spans: [
										{
											traceId,
											spanId,
											name,
											startTimeUnixNano: startNs.toString(),
											endTimeUnixNano: endNs.toString(),
											attributes: [{ key: "count", value: { intValue: attrInt.toString() } }],
										},
									],
								},
							],
						},
					],
				};
				const traceProto = encodeOtlpTracesProto({
					resourceSpans: [
						{
							resource: { attributes: [{ key: "service.name", value: { stringValue: "prop-svc" } }] },
							scopeSpans: [
								{
									spans: [
										{
											traceId: traceId.toLowerCase(),
											spanId: spanId.toLowerCase(),
											name,
											startTimeUnixNano: startNs,
											endTimeUnixNano: endNs,
											attributes: [{ key: "count", value: { intValue: attrInt } }],
										},
									],
								},
							],
						},
					],
				});
				expect(spanRows(decodeOtlpTracesProto(traceProto, 10), "tartan", received)).toEqual(
					spanRows(traceJson, "tartan", received),
				);

				const metricJson = {
					resourceMetrics: [
						{
							resource: { attributes: [{ key: "service.name", value: { stringValue: "prop-svc" } }] },
							scopeMetrics: [
								{
									metrics: [
										{
											name: "prop.sum",
											sum: {
												aggregationTemporality: 2,
												dataPoints: [
													{
														timeUnixNano: endNs.toString(),
														asInt: asInt.toString(),
														attributes: [{ key: "k", value: { intValue: attrInt.toString() } }],
													},
												],
											},
										},
										{
											name: "prop.hist",
											histogram: {
												aggregationTemporality: 1,
												dataPoints: [
													{
														timeUnixNano: endNs.toString(),
														count: "3",
														explicitBounds: [1, 5],
														bucketCounts: ["1", "1", "1"],
														attributes: [],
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
				const metricProto = encodeOtlpMetricsProto(
					{
						resourceMetrics: [
							{
								resource: { attributes: [{ key: "service.name", value: { stringValue: "prop-svc" } }] },
								scopeMetrics: [
									{
										metrics: [
											{
												name: "prop.sum",
												sum: {
													aggregationTemporality: 2,
													dataPoints: [
														{
															timeUnixNano: endNs,
															asInt,
															attributes: [{ key: "k", value: { intValue: attrInt } }],
														},
													],
												},
											},
											{
												name: "prop.hist",
												histogram: {
													aggregationTemporality: 1,
													dataPoints: [
														{
															timeUnixNano: endNs,
															count: 3n,
															explicitBounds: [1, 5],
															bucketCounts: [1n, 1n, 1n],
														},
													],
												},
											},
										],
									},
								],
							},
						],
					},
					{ packed },
				);
				expect(await metricRows(decodeOtlpMetricsProto(metricProto, 10), "tartan", received)).toEqual(
					await metricRows(metricJson, "tartan", received),
				);
			},
		),
		{ seed: SEED, numRuns: NUM_RUNS },
	);
});
