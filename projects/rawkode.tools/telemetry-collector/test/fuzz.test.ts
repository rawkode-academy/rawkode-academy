import { expect, test } from "bun:test";
import { safeAttributes, scrubText, templatePath } from "@rawkodeacademy/worker-telemetry/scrub";
import { parse, read, Reject } from "../src/envelope";
import { cfSpanRows, metricRows, spanRows } from "../src/otlp";
import { decodeOtlpMetricsProto, decodeOtlpTracesProto } from "../src/otlp-proto";
import { encodeOtlpMetricsProto, encodeOtlpTracesProto } from "./otlp-proto-encoder";

const SEED = 0x51a7c0de;
const MUTATIONS = 1_000;
console.info(`fuzz.test.ts PRNG seed=0x${SEED.toString(16)} mutations=${MUTATIONS}`);

function makeRng(seed: number) {
	let state = seed >>> 0;
	return () => {
		state ^= state << 13;
		state ^= state >>> 17;
		state ^= state << 5;
		return state >>> 0;
	};
}

function mutateBytes(base: Uint8Array, rng: () => number): Uint8Array {
	const op = rng() % 5;
	if (op === 0 && base.length > 1) {
		return base.subarray(0, rng() % base.length);
	}
	const copy = new Uint8Array(base);
	if (op === 1 && copy.length > 0) {
		const count = 1 + (rng() % 4);
		for (let i = 0; i < count; i++) copy[rng() % copy.length] = rng() & 0xff;
		return copy;
	}
	if (op === 2 && copy.length > 0) {
		const idx = rng() % copy.length;
		const out = new Uint8Array(copy.length + 1);
		out.set(copy.subarray(0, idx), 0);
		out[idx] = rng() & 0xff;
		out.set(copy.subarray(idx), idx + 1);
		return out;
	}
	if (op === 3 && copy.length > 0) {
		const idx = rng() % copy.length;
		const out = new Uint8Array(copy.length - 1);
		out.set(copy.subarray(0, idx), 0);
		out.set(copy.subarray(idx + 1), idx);
		return out;
	}
	const len = rng() % 96;
	const rand = new Uint8Array(len);
	for (let i = 0; i < len; i++) rand[i] = rng() & 0xff;
	return rand;
}

test("fuzz: Sentry envelope parse() rejects malformed input cleanly with Reject", () => {
	const rng = makeRng(SEED);
	const base = new TextEncoder().encode(
		JSON.stringify({ event_id: "a".repeat(32) }) +
			"\n" +
			JSON.stringify({ type: "event" }) +
			"\n" +
			JSON.stringify({ event_id: "a".repeat(32), message: "hi" }),
	);
	for (let i = 0; i < MUTATIONS; i++) {
		const input = mutateBytes(base, rng);
		try {
			parse(input, { allowLogs: (i & 1) === 0, maxDropped: 5 });
		} catch (e) {
			expect(e).toBeInstanceOf(Reject);
			expect([400, 413, 422]).toContain((e as Reject).status);
		}
	}
	// Regression corpus: truncated length, invalid UTF-8, negative length, duplicate event.
	for (const bad of [
		new Uint8Array([0x7b, 0x7d, 0x0a, 0x7b, 0x22, 0x74, 0x79, 0x70, 0x65, 0x22, 0x3a, 0x22, 0x65, 0x76, 0x65, 0x6e, 0x74, 0x22, 0x2c, 0x22, 0x6c, 0x65, 0x6e, 0x67, 0x74, 0x68, 0x22, 0x3a, 0x2d, 0x31, 0x7d]),
		new Uint8Array([0xff, 0xfe, 0x0a]),
	]) {
		expect(() => parse(bad)).toThrow(Reject);
	}
});

test("fuzz: OTLP proto3 decoders reject invalid wire bytes cleanly with Reject(400|413)", () => {
	const rng = makeRng(SEED + 1);
	const nowNs = BigInt(Date.now()) * 1_000_000n;
	const baseTrace = encodeOtlpTracesProto({
		resourceSpans: [
			{
				resource: { attributes: [{ key: "service.name", value: { stringValue: "fuzz" } }] },
				scopeSpans: [
					{
						spans: [
							{
								traceId: "1".repeat(32),
								spanId: "2".repeat(16),
								name: "op",
								startTimeUnixNano: nowNs,
								endTimeUnixNano: nowNs + 1_000n,
							},
						],
					},
				],
			},
		],
	});
	const baseMetrics = encodeOtlpMetricsProto({
		resourceMetrics: [
			{
				scopeMetrics: [
					{
						metrics: [
							{
								name: "hist",
								histogram: {
									dataPoints: [
										{
											timeUnixNano: nowNs,
											count: 2n,
											explicitBounds: [0.5],
											bucketCounts: [1n, 1n],
										},
									],
								},
							},
						],
					},
				],
			},
		],
	});

	for (let i = 0; i < MUTATIONS; i++) {
		try {
			decodeOtlpTracesProto(mutateBytes(baseTrace, rng), 64);
		} catch (e) {
			expect(e).toBeInstanceOf(Reject);
			expect([400, 413]).toContain((e as Reject).status);
		}
		try {
			decodeOtlpMetricsProto(mutateBytes(baseMetrics, rng), 64);
		} catch (e) {
			expect(e).toBeInstanceOf(Reject);
			expect([400, 413]).toContain((e as Reject).status);
		}
	}
});

test("fuzz: OTLP JSON builders tolerate hostile ToPrimitive and mutated shapes without throwing", async () => {
	const rng = makeRng(SEED + 2);
	const hostile = { toString: 1, valueOf: 2 };
	const nullProto = Object.create(null) as Record<string, unknown>;
	nullProto.x = hostile;
	const pool: unknown[] = [null, undefined, 0, -1, Number.NaN, "", "bad", hostile, nullProto, [], {}, { length: -1 }];
	const now = Date.now();
	for (let i = 0; i < MUTATIONS; i++) {
		const pick = () => pool[rng() % pool.length];
		const body = {
			resourceSpans: [
				{
					resource: { attributes: [{ key: pick(), value: { stringValue: pick() } }] },
					scopeSpans: [
						{
							spans: [
								{
									traceId: pick(),
									spanId: pick(),
									parentSpanId: pick(),
									name: pick(),
									kind: pick(),
									startTimeUnixNano: pick(),
									endTimeUnixNano: pick(),
									status: pick(),
									attributes: pick(),
									events: pick(),
								},
							],
						},
					],
				},
			],
			resourceMetrics: [
				{
					resource: pick(),
					scopeMetrics: [
						{
							scope: { name: pick() },
							metrics: [
								{
									name: pick(),
									unit: pick(),
									sum: { aggregationTemporality: pick(), dataPoints: [{ asInt: pick(), timeUnixNano: pick(), attributes: pick() }] },
								},
							],
						},
					],
				},
			],
		};
		expect(() => spanRows(body, "fuzz", now)).not.toThrow();
		expect(() => cfSpanRows(body, { "star-catcher": "star-catcher" }, now)).not.toThrow();
		await metricRows(body, "fuzz", now);
	}
});

test("fuzz: streaming gzip read() preserves Reject(413) across TransformStream and handles corrupt bytes with 400", async () => {
	const rng = makeRng(SEED + 3);
	// Compressed overflow: incompressible random bytes exceeding maxCompressed.
	const noisy = new Uint8Array(4096);
	for (let i = 0; i < noisy.length; i++) noisy[i] = rng() & 0xff;
	const overCompressed = Bun.gzipSync(noisy);
	expect(overCompressed.byteLength).toBeGreaterThan(256);
	try {
		await read(
			new Request("https://t.test/", { method: "POST", body: overCompressed }),
			65536,
			true,
			256,
		);
		throw new Error("expected Reject(413)");
	} catch (e) {
		expect(e).toBeInstanceOf(Reject);
		expect((e as Reject).status).toBe(413);
	}

	// Unpacked overflow (gzip bomb): tiny compressed, huge unpacked.
	const bomb = Bun.gzipSync(Buffer.alloc(200_000, 65));
	expect(bomb.byteLength).toBeLessThan(1024);
	try {
		await read(
			new Request("https://t.test/", { method: "POST", body: bomb }),
			65536,
			true,
			65536,
		);
		throw new Error("expected Reject(413)");
	} catch (e) {
		expect(e).toBeInstanceOf(Reject);
		expect((e as Reject).status).toBe(413);
	}

	// Corrupt gzip streams return 400 or 413, never unhandled rejections or 500s.
	const validGz = Bun.gzipSync(Buffer.from('{"hello":"world"}'));
	for (let i = 0; i < 200; i++) {
		const mutated = mutateBytes(validGz, rng);
		try {
			await read(
				new Request("https://t.test/", { method: "POST", body: mutated }),
				1024,
				true,
				1024,
			);
		} catch (e) {
			expect(e).toBeInstanceOf(Reject);
			expect([400, 413]).toContain((e as Reject).status);
		}
	}
});

test("fuzz: scrubText, templatePath, and safeAttributes stay under 50ms on 64 KiB adversarial inputs", () => {
	const rng = makeRng(SEED + 4);
	const alphabet = "abcdefghijklmnopqrstuvwxyz0123456789.:/=?@_-&; ";
	const adversarial = [
		"token.".repeat(10922),
		"password_".repeat(7281),
		"a".repeat(65536),
		"a.".repeat(32768) + "!",
		"1:".repeat(32768) + "z",
		"a:a:".repeat(16384) + "::z",
		"eyJ" + "a".repeat(32000) + "." + "b".repeat(32000),
		"https://a.test/" + "x".repeat(65000) + "?q=" + "y".repeat(500),
		"Bearer " + " ".repeat(65500) + "!",
		"/12345".repeat(10922),
		"https://".repeat(8192),
		"https://a.b/".repeat(5461),
	];
	for (const input of adversarial) {
		const t0 = performance.now();
		scrubText(input);
		scrubText(input, 65536);
		templatePath(input);
		safeAttributes({ ["attr_" + "x".repeat(40)]: input });
		expect(performance.now() - t0).toBeLessThan(50);
	}
	for (let i = 0; i < MUTATIONS; i++) {
		const len = 32 + (rng() % 512);
		let str = "";
		for (let j = 0; j < len; j++) str += alphabet[rng() % alphabet.length]!;
		const t0 = performance.now();
		scrubText(str);
		templatePath(str);
		safeAttributes({ note: str });
		expect(performance.now() - t0).toBeLessThan(50);
	}
});

test("fuzz: proto3 empty KeyValue floods abort with Reject(413) in under 20ms", () => {
	const varint = (n: number): number[] => {
		const out: number[] = [];
		let v = n;
		while (v >= 0x80) {
			out.push((v & 0x7f) | 0x80);
			v >>>= 7;
		}
		out.push(v);
		return out;
	};
	const wrap = (field: number, payload: Uint8Array) => {
		const head = new Uint8Array([(field << 3) | 2, ...varint(payload.byteLength)]);
		const out = new Uint8Array(head.byteLength + payload.byteLength);
		out.set(head, 0);
		out.set(payload, head.byteLength);
		return out;
	};

	const attrs125k = new Uint8Array(125_000 * 2);
	for (let i = 0; i < 125_000; i++) attrs125k[i * 2] = 0x4a;
	const traceFlood = wrap(1, wrap(2, wrap(2, attrs125k)));
	const t0 = performance.now();
	try {
		decodeOtlpTracesProto(traceFlood, 64);
		throw new Error("expected Reject(413)");
	} catch (e) {
		expect(e).toBeInstanceOf(Reject);
		expect((e as Reject).status).toBe(413);
	}
	expect(performance.now() - t0).toBeLessThan(20);

	const attrs500k = new Uint8Array(500_000 * 2);
	for (let i = 0; i < 500_000; i++) attrs500k[i * 2] = 0x3a;
	const metricFlood = wrap(1, wrap(2, wrap(2, wrap(5, wrap(1, attrs500k)))));
	const t1 = performance.now();
	try {
		decodeOtlpMetricsProto(metricFlood, 10_000);
		throw new Error("expected Reject(413)");
	} catch (e) {
		expect(e).toBeInstanceOf(Reject);
		expect((e as Reject).status).toBe(413);
	}
	expect(performance.now() - t1).toBeLessThan(20);
});
