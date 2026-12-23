import { beforeAll, expect, test } from "bun:test";
import { exportJWK, generateKeyPair, SignJWT, type JWK } from "jose";
import { audience, type Issuer } from "../src/auth";
import { ingestOtlp, type Env } from "../src/collector";

const issuer = "https://forge.test";
const subject = "tartan-telemetry";
let key: CryptoKey;
let jwk: JWK;

beforeAll(async () => {
	const pair = await generateKeyPair("ES256");
	key = pair.privateKey;
	jwk = { ...(await exportJWK(pair.publicKey)), kid: "k1", alg: "ES256" };
});

interface Claims {
	iss?: string;
	sub?: string;
	aud?: string;
	iat?: number;
	exp?: number;
	key?: CryptoKey;
}
const seconds = () => Math.floor(Date.now() / 1000);
const token = (claims: Claims = {}) =>
	new SignJWT({})
		.setProtectedHeader({ alg: "ES256", kid: "k1" })
		.setIssuer(claims.iss ?? issuer)
		.setSubject(claims.sub ?? subject)
		.setAudience(claims.aud ?? audience)
		.setIssuedAt(claims.iat ?? seconds())
		.setExpirationTime(claims.exp ?? seconds() + 600)
		.sign(claims.key ?? key);

function setup(overrides: Partial<Env> = {}) {
	const metrics: any[] = [];
	const spans: any[] = [];
	const batches: number[] = [];
	const issuers: Issuer[] = [
		{ issuer, project: "tartan", subjects: [subject], keys: { keys: [jwk] } },
		{ issuer: "https://cluster.test", project: "tartan", subjects: [subject] },
	];
	const env: Env = {
		QUOTA: { limit: async () => ({ success: true }) },
		METRICS: {
			send: async (batch) => {
				batches.push(batch.length);
				metrics.push(...batch.map((r) => r.value));
			},
		},
		SPANS: { send: async (batch) => void spans.push(...batch.map((r) => r.value)) },
		OTLP_ISSUERS: issuers,
		...overrides,
	};
	const send = async (path: string, body: unknown, init: { token?: string; headers?: Record<string, string>; raw?: BodyInit } = {}) =>
		ingestOtlp(
			new Request(`https://telemetry.rawkode.tools${path}`, {
				method: "POST",
				headers: {
					authorization: `Bearer ${init.token ?? (await token())}`,
					"content-type": "application/json",
					...init.headers,
				},
				body: init.raw ?? JSON.stringify(body),
			}),
			env,
		);
	return { metrics, spans, batches, send, env };
}

const nanos = (ms: number) => `${ms}000000`;
const attr = (key: string, value: string) => ({ key, value: { stringValue: value } });
const resource = {
	attributes: [
		attr("service.name", "tartan-forge"),
		attr("service.instance.id", "m1"),
		attr("service.version", "abc"),
		attr("deployment.environment.name", "production"),
		attr("host.name", "SECRET"),
	],
};
const metricsBody = (...metrics: object[]) => ({
	resourceMetrics: [{ resource, scopeMetrics: [{ scope: { name: "tartan" }, metrics }] }],
});
const sum = (value: number, attributes: object[] = [], temporality = 1) => ({
	name: "tartan.git.push",
	unit: "{push}",
	sum: {
		aggregationTemporality: temporality,
		isMonotonic: true,
		dataPoints: [
			{ attributes, startTimeUnixNano: nanos(Date.now() - 60_000), timeUnixNano: nanos(Date.now()), asInt: String(value) },
		],
	},
});

test("stores a counter, a gauge and a histogram", async () => {
	const { metrics, send } = setup();
	const now = Date.now();
	const response = await send(
		"/v1/metrics",
		metricsBody(
			sum(3, [attr("result", "ok"), attr("kind", "branch"), attr("tartan.client.credentials", "session"), attr("user.email", "SECRET")]),
			{ name: "process.memory.usage", unit: "By", gauge: { dataPoints: [{ timeUnixNano: nanos(now), asDouble: 12.5 }] } },
			{
				name: "http.server.request.duration",
				unit: "s",
				histogram: {
					aggregationTemporality: 1,
					dataPoints: [
						{ timeUnixNano: nanos(now), count: "3", sum: 0.6, min: 0.1, max: 0.4, explicitBounds: [0.1, 0.5], bucketCounts: ["1", "2", "0"] },
					],
				},
			},
		),
	);
	expect(response.status).toBe(200);
	expect(await response.json()).toEqual({});
	expect(metrics).toHaveLength(3);
	expect(metrics[0]).toMatchObject({
		project: "tartan",
		service: "tartan-forge",
		instance: "m1",
		environment: "production",
		release: "abc",
		metric: "tartan.git.push",
		kind: "sum",
		unit: "{push}",
		temporality: "delta",
		value: "3",
		attributes: '{"kind":"branch","result":"ok","tartan.client.credentials":"session"}',
	});
	expect(metrics[1]).toMatchObject({ kind: "gauge", value: "12.5", temporality: "" });
	expect(metrics[2]).toMatchObject({
		kind: "histogram",
		value: "",
		count: "3",
		total: "0.6",
		min: "0.1",
		max: "0.4",
		bounds: "[0.1,0.5]",
		buckets: "[1,2,0]",
	});
	expect(JSON.stringify(metrics)).not.toContain("SECRET");
});

test("drops a delta point that did not move and keeps a cumulative one", async () => {
	const { metrics, send } = setup();
	await send("/v1/metrics", metricsBody(sum(0), sum(0, [], 2)));
	expect(metrics.map((m) => m.temporality)).toEqual(["cumulative"]);
});

test("points that differ only in a dropped attribute keep their own id", async () => {
	const { metrics, send } = setup();
	const body = metricsBody(sum(1, [attr("user.email", "a@example.com")]), sum(1, [attr("user.email", "b@example.com")]));
	await send("/v1/metrics", body);
	await send("/v1/metrics", body);
	expect(new Set(metrics.map((m) => m.point_id)).size).toBe(2);
});

test("stores spans, and drops one without ids", async () => {
	const { spans, send } = setup();
	const start = Date.now() - 1000;
	const span = {
		traceId: "A".repeat(32),
		spanId: "b".repeat(16),
		parentSpanId: "c".repeat(16),
		name: "GET /-/api/tree/{path}",
		kind: 2,
		startTimeUnixNano: nanos(start),
		endTimeUnixNano: nanos(start + 250),
		status: { code: 2, message: "failed for jane.doe@example.com" },
		attributes: [attr("http.route", "/-/api/tree/{path}"), attr("session.token", "SECRET"), attr("user_agent.original", "Mozilla/5.0 (X11; Linux) jane.doe@example.com")],
		events: [{ name: "retry", timeUnixNano: nanos(start), attributes: [attr("password", "SECRET")] }],
	};
	const response = await send("/v1/traces", {
		resourceSpans: [{ resource, scopeSpans: [{ spans: [span, { ...span, spanId: "" }] }] }],
	});
	expect(response.status).toBe(200);
	expect(spans).toHaveLength(1);
	expect(spans[0]).toMatchObject({
		trace_id: "a".repeat(32),
		parent_span_id: "c".repeat(16),
		name: "GET /-/api/tree/{path}",
		kind: "server",
		duration_ms: "250",
		status: "error",
		attributes: '{"http.route":"/-/api/tree/{path}","user_agent.original":"Mozilla/5.0 (X11; Linux) [email]"}',
	});
	expect(spans[0].attributes).not.toContain("jane.doe");
	expect(spans[0].status_message).not.toContain("jane.doe");
	expect(JSON.stringify(spans)).not.toContain("SECRET");
});

test("takes a gzipped body and splits a large batch", async () => {
	const { metrics, batches, send } = setup();
	const many = Array.from({ length: 4000 }, (_, n) => sum(1, [attr("route", `r${n}`)]));
	const response = await send("/v1/metrics", null, {
		headers: { "content-encoding": "gzip" },
		raw: Bun.gzipSync(Buffer.from(JSON.stringify(metricsBody(...many)))),
	});
	expect(response.status).toBe(200);
	expect(metrics).toHaveLength(4000);
	expect(batches.length).toBeGreaterThan(1);
});

test("refuses every token but the right one", async () => {
	const { metrics, send } = setup();
	const other = (await generateKeyPair("ES256")).privateKey;
	const now = seconds();
	const bad: Record<string, string> = {
		"another key": await token({ key: other }),
		"unknown issuer": await token({ iss: "https://evil.test" }),
		"issuer without keys": await token({ iss: "https://cluster.test" }),
		"another subject": await token({ sub: "tartan-ci" }),
		"another audience": await token({ aud: "https://vault.test" }),
		expired: await token({ iat: now - 900, exp: now - 300 }),
		"issued two days ago": await token({ iat: now - 172_800, exp: now + 600 }),
		garbage: "abc",
	};
	for (const [name, value] of Object.entries(bad)) {
		expect([name, (await send("/v1/metrics", metricsBody(sum(1)), { token: value })).status]).toEqual([name, 401]);
	}
	expect(metrics).toHaveLength(0);
});

test("takes a cluster's token, signed with a key from the configuration", async () => {
	const pair = await generateKeyPair("RS256");
	const cluster: Issuer = {
		issuer: "https://kubernetes.test:6443",
		project: "tartan",
		subjects: ["system:serviceaccount:tartan:tartan-collector"],
		keys: { keys: [{ ...(await exportJWK(pair.publicKey)), kid: "c1", alg: "RS256", use: "sig" }] },
	};
	const { metrics, send } = setup({ OTLP_ISSUERS: [cluster] });
	const sign = (sub: string) =>
		new SignJWT({ "kubernetes.io": { namespace: "tartan" } })
			.setProtectedHeader({ alg: "RS256", kid: "c1" })
			.setIssuer(cluster.issuer)
			.setSubject(sub)
			.setAudience([audience])
			.setIssuedAt()
			.setExpirationTime("1h")
			.sign(pair.privateKey);
	const status = async (sub: string) =>
		(await send("/v1/metrics", metricsBody(sum(1)), { token: await sign(sub) })).status;
	expect(await status("system:serviceaccount:default:tartan-collector")).toBe(401);
	expect(metrics).toHaveLength(0);
	expect(await status("system:serviceaccount:tartan:tartan-collector")).toBe(200);
	expect(metrics).toHaveLength(1);
});

test("answers like a collector", async () => {
	const body = metricsBody(sum(1));
	const { send, env } = setup();
	expect((await send("/v1/logs", {})).status).toBe(404);
	expect((await ingestOtlp(new Request("https://t.test/v1/metrics"), env)).status).toBe(405);
	expect((await send("/v1/metrics", body, { headers: { "content-type": "application/x-protobuf" } })).status).toBe(415);
	expect((await send("/v1/metrics", body, { headers: { "content-encoding": "br" } })).status).toBe(415);
	expect((await send("/v1/metrics", null, { raw: "{" })).status).toBe(400);
	expect((await send("/v1/metrics", null, { raw: "x", headers: { "content-encoding": "gzip" } })).status).toBe(400);
	// Small on the wire, too large once unpacked.
	const bomb = Bun.gzipSync(Buffer.alloc(5 * 1024 * 1024, 32));
	expect((await send("/v1/metrics", null, { raw: bomb, headers: { "content-encoding": "gzip" } })).status).toBe(413);
	const busy = await setup({ QUOTA: { limit: async () => ({ success: false }) } }).send("/v1/metrics", body);
	expect([busy.status, busy.headers.get("retry-after")]).toEqual([429, "60"]);
	expect((await setup({ METRICS: undefined }).send("/v1/metrics", body)).status).toBe(503);
});
