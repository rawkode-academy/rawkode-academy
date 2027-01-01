import { beforeAll, expect, spyOn, test } from "bun:test";
import { exportJWK, generateKeyPair, SignJWT, type JWK } from "jose";
import { audience, type Issuer, type PublicProject } from "../src/auth";
import { ingestOtlp, type DiagnosticLog, type Env } from "../src/collector";
import { cfSpanRows, metricRows, spanRows } from "../src/otlp";
import { buildCloudflareOtlpFixture, buildCuenvTraceFixture } from "./otlp-proto-encoder";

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
	expect((await send("/v1/metrics", body, { headers: { "content-type": "text/plain" } })).status).toBe(415);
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

test("Phase 4: public-key traces enforce CORS, caps, instance/user_agent drop, /v1/metrics 403, and mutual exclusivity", async () => {
	const cliKey = "1".repeat(32);
	const webKey = "2".repeat(32);
	const errOnlyKey = "3".repeat(32);
	const revokedKey = "4".repeat(32);
	const originA = "https://web-a.rawkode.academy";
	const originB = "https://web-b.rawkode.academy";
	const publicProjects: PublicProject[] = [
		{
			project: "cuenv-cli",
			sentry_project_id: "2",
			keys: [
				{ id: "k1", value: cliKey, active: true },
				{ id: "k-rev", value: revokedKey, active: false },
			],
			signals: ["traces"],
			allow_browser: false,
			origins: [],
		},
		{
			project: "web-app",
			sentry_project_id: "3",
			keys: [{ id: "k2", value: webKey, active: true }],
			signals: ["traces"],
			allow_browser: true,
			origins: [originA, originB],
		},
		{
			project: "err-only",
			sentry_project_id: "4",
			keys: [{ id: "k3", value: errOnlyKey, active: true }],
			signals: ["errors"],
			allow_browser: true,
			origins: ["https://err-only.rawkode.academy"],
		},
	];
	const { spans, env } = setup({
		PUBLIC_PROJECTS: publicProjects,
		IP_HASH_SALT: "trace-salt",
		PUBLIC_IP_QUOTA: { limit: async () => ({ success: true }) },
		PUBLIC_IP_GLOBAL_QUOTA: { limit: async () => ({ success: true }) },
		PUBLIC_PROJECT_QUOTA: { limit: async () => ({ success: true }) },
	});

	// OPTIONS /v1/traces uses union of origins for allow_browser && traces only.
	const optOk = await ingestOtlp(
		new Request("https://telemetry.rawkode.tools/v1/traces", {
			method: "OPTIONS",
			headers: { origin: originB },
		}),
		env,
	);
	expect(optOk.status).toBe(204);
	expect(optOk.headers.get("access-control-allow-origin")).toBe(originB);
	expect(optOk.headers.get("vary")).toBe("Origin");
	expect(optOk.headers.get("access-control-max-age")).toBe("600");
	expect(
		(
			await ingestOtlp(
				new Request("https://telemetry.rawkode.tools/v1/traces", {
					method: "OPTIONS",
					headers: { origin: "https://err-only.rawkode.academy" },
				}),
				env,
			)
		).status,
	).toBe(403);

	// Uncompressed cuenv protobuf trace drops instance and user_agent.original.
	const cuenv = buildCuenvTraceFixture(Date.now());
	const cliRes = await ingestOtlp(
		new Request("https://telemetry.rawkode.tools/v1/traces", {
			method: "POST",
			headers: {
				"x-telemetry-key": cliKey,
				"cf-connecting-ip": "198.51.100.55",
				"content-type": "application/x-protobuf",
			},
			body: cuenv.bytes,
		}),
		env,
	);
	expect(cliRes.status).toBe(200);
	expect(cliRes.headers.get("content-type")).toBe("application/x-protobuf");
	expect(spans).toHaveLength(1);
	expect(spans[0].project).toBe("cuenv-cli");
	expect(spans[0].instance).toBe("");
	expect(spans[0].attributes).not.toContain("user_agent.original");
	expect(spans[0].attributes).not.toContain("jane.doe");

	// Browser POST echoes exact Origin and Vary: Origin.
	const now = Date.now();
	const webRes = await ingestOtlp(
		new Request("https://telemetry.rawkode.tools/v1/traces", {
			method: "POST",
			headers: {
				"x-telemetry-key": webKey,
				"cf-connecting-ip": "198.51.100.55",
				origin: originA,
				"content-type": "application/json",
			},
			body: JSON.stringify({
				resourceSpans: [
					{
						resource: { attributes: [attr("service.name", "web"), attr("service.instance.id", "browser-1")] },
						scopeSpans: [
							{
								spans: [
									{
										traceId: "a".repeat(32),
										spanId: "b".repeat(16),
										startTimeUnixNano: nanos(now),
										endTimeUnixNano: nanos(now + 10),
										attributes: Array.from({ length: 20 }, (_, i) => attr(`k${i}`, `v${i}`)),
										events: Array.from({ length: 6 }, (_, i) => ({ name: `e${i}`, timeUnixNano: nanos(now) })),
									},
								],
							},
						],
					},
				],
			}),
		}),
		env,
	);
	expect(webRes.status).toBe(200);
	expect(webRes.headers.get("access-control-allow-origin")).toBe(originA);
	expect(webRes.headers.get("vary")).toBe("Origin");
	expect(spans[1].instance).toBe("");
	expect(Object.keys(JSON.parse(spans[1].attributes))).toHaveLength(16);
	expect(JSON.parse(spans[1].events)).toHaveLength(4);

	// Public 65-span batch -> 413.
	const spans65 = {
		resourceSpans: [
			{
				scopeSpans: [
					{
						spans: Array.from({ length: 65 }, (_, i) => ({
							traceId: "a".repeat(32),
							spanId: (i + 1).toString(16).padStart(16, "0"),
							startTimeUnixNano: nanos(now),
							endTimeUnixNano: nanos(now),
						})),
					},
				],
			},
		],
	};
	expect(
		(
			await ingestOtlp(
				new Request("https://telemetry.rawkode.tools/v1/traces", {
					method: "POST",
					headers: {
						"x-telemetry-key": cliKey,
						"cf-connecting-ip": "198.51.100.55",
						"content-type": "application/json",
					},
					body: JSON.stringify(spans65),
				}),
				env,
			)
		).status,
	).toBe(413);

	// Public /v1/metrics -> 403 for active key, 401 for revoked key.
	expect(
		(
			await ingestOtlp(
				new Request("https://telemetry.rawkode.tools/v1/metrics", {
					method: "POST",
					headers: { "x-telemetry-key": cliKey, "content-type": "application/json" },
					body: "{}",
				}),
				env,
			)
		).status,
	).toBe(403);
	expect(
		(
			await ingestOtlp(
				new Request("https://telemetry.rawkode.tools/v1/metrics", {
					method: "POST",
					headers: { "x-telemetry-key": revokedKey, "content-type": "application/json" },
					body: "{}",
				}),
				env,
			)
		).status,
	).toBe(401);

	// Mutual exclusivity across Authorization, X-CF-Telemetry-Token, X-Telemetry-Key -> 401.
	const oidcTok = await token();
	const conflictHeaders: Array<Record<string, string>> = [
		{ authorization: `Bearer ${oidcTok}`, "x-telemetry-key": cliKey },
		{ authorization: `Bearer ${oidcTok}`, "x-cf-telemetry-token": "cf-tok" },
		{ "x-telemetry-key": cliKey, "x-cf-telemetry-token": "cf-tok" },
	];
	for (const headers of conflictHeaders) {
		expect(
			(
				await ingestOtlp(
					new Request("https://telemetry.rawkode.tools/v1/traces", {
						method: "POST",
						headers: { "content-type": "application/json", ...headers },
						body: "{}",
					}),
					env,
				)
			).status,
		).toBe(401);
	}

	// Browser POST /v1/traces 401 (missing or conflicting auth) echoes exact Origin and Vary: Origin.
	const missingAuthBrowser = await ingestOtlp(
		new Request("https://telemetry.rawkode.tools/v1/traces", {
			method: "POST",
			headers: { origin: originA, "content-type": "application/json" },
			body: "{}",
		}),
		env,
	);
	expect(missingAuthBrowser.status).toBe(401);
	expect(missingAuthBrowser.headers.get("access-control-allow-origin")).toBe(originA);
	expect(missingAuthBrowser.headers.get("vary")).toBe("Origin");

	const conflictAuthBrowser = await ingestOtlp(
		new Request("https://telemetry.rawkode.tools/v1/traces", {
			method: "POST",
			headers: {
				origin: originB,
				authorization: `Bearer ${oidcTok}`,
				"x-telemetry-key": webKey,
				"content-type": "application/json",
			},
			body: "{}",
		}),
		env,
	);
	expect(conflictAuthBrowser.status).toBe(401);
	expect(conflictAuthBrowser.headers.get("access-control-allow-origin")).toBe(originB);
	expect(conflictAuthBrowser.headers.get("vary")).toBe("Origin");

	const disallowedOrigin401 = await ingestOtlp(
		new Request("https://telemetry.rawkode.tools/v1/traces", {
			method: "POST",
			headers: { origin: "https://evil.example", "content-type": "application/json" },
			body: "{}",
		}),
		env,
	);
	expect(disallowedOrigin401.status).toBe(401);
	expect(disallowedOrigin401.headers.get("access-control-allow-origin")).toBeNull();
	expect(disallowedOrigin401.headers.get("vary")).toBeNull();
});

test("Phase 5: cf-otlp dual-secret auth, empty handshake, mixed batch, and dedicated allowlist", async () => {
	const quotaKeys: string[] = [];
	const { spans, env } = setup({
		CF_WORKER_PROJECTS: { "star-catcher": "star-catcher" },
		CF_OTLP_TOKENS: JSON.stringify(["old-secret-token", "new-secret-token"]),
		QUOTA: {
			limit: async ({ key }) => {
				quotaKeys.push(key);
				return { success: true };
			},
		},
	});
	const postCf = (body: unknown, tok = "new-secret-token", ct = "application/json", overrideEnv = env) =>
		ingestOtlp(
			new Request("https://telemetry.rawkode.tools/v1/traces", {
				method: "POST",
				headers: { "x-cf-telemetry-token": tok, "content-type": ct },
				body: typeof body === "string" ? body : JSON.stringify(body),
			}),
			overrideEnv,
		);

	// Bad token -> 401; protobuf -> 415; invalid CF_OTLP_TOKENS -> 503.
	expect((await postCf({ resourceSpans: [] }, "wrong-token")).status).toBe(401);
	expect((await postCf({ resourceSpans: [] }, "new-secret-token", "application/x-protobuf")).status).toBe(415);
	expect((await postCf({ resourceSpans: [] }, "new-secret-token", "application/json", { ...env, CF_OTLP_TOKENS: "bad" })).status).toBe(503);

	// Empty verification handshake with BOTH old and new tokens -> 200 {}.
	for (const tok of ["old-secret-token", "new-secret-token"]) {
		const res = await postCf({ resourceSpans: [] }, tok);
		expect(res.status).toBe(200);
		expect(await res.json()).toEqual({});
	}
	expect(quotaKeys).toEqual(["cf-otlp:ingest", "cf-otlp:ingest"]);

	// All-unlisted non-empty batch -> 200 {}, zero rows written, unlisted_worker log with project: "unknown".
	const unlistedOnly = buildCloudflareOtlpFixture(Date.now(), { serviceName: "rogue-worker" }).payload;
	const unlistedLogs: string[] = [];
	const unlistedSpy = spyOn(console, "info").mockImplementation((msg) => void unlistedLogs.push(String(msg)));
	let unlistedRes: Response;
	try {
		unlistedRes = await postCf(unlistedOnly);
	} finally {
		unlistedSpy.mockRestore();
	}
	expect(unlistedRes.status).toBe(200);
	expect(unlistedRes.headers.get("content-type")).toBe("application/json");
	expect(await unlistedRes.json()).toEqual({});
	expect(spans).toHaveLength(0);
	const parsedUnlistedLogs = unlistedLogs.map((l) => JSON.parse(l) as DiagnosticLog);
	expect(parsedUnlistedLogs).toEqual([
		expect.objectContaining({
			project: "unknown",
			status: 200,
			reason: "unlisted_worker",
			rows: 0,
			dropped: 1,
		}),
	]);
	expect(unlistedLogs.join("\n")).not.toContain("rogue-worker");

	// Mixed batch: listed star-catcher stored, unlisted rogue-worker dropped and logged with project: "unknown".
	const listed = buildCloudflareOtlpFixture(Date.now(), { serviceName: "star-catcher" });
	const mixed = { resourceSpans: [...listed.payload.resourceSpans, ...unlistedOnly.resourceSpans] };
	const logged: string[] = [];
	const spy = spyOn(console, "info").mockImplementation((msg) => void logged.push(String(msg)));
	let res: Response;
	try {
		res = await postCf(mixed);
	} finally {
		spy.mockRestore();
	}
	expect(res.status).toBe(200);
	expect(await res.json()).toEqual({});
	expect(spans).toHaveLength(1);

	const parsedLogs = logged.map((l) => JSON.parse(l) as DiagnosticLog);
	expect(parsedLogs.some((l) => l.project === "unknown" && l.reason === "unlisted_worker")).toBe(true);
	expect(logged.join("\n")).not.toContain("rogue-worker");

	const stored = spans[0];
	const storedJson = JSON.stringify(stored);
	const attrs = JSON.parse(stored.attributes) as Record<string, unknown>;
	const events = JSON.parse(stored.events) as Array<{ name: string; attributes: Record<string, unknown> }>;

	expect(stored.project).toBe("star-catcher");
	expect(stored.release).toBe("0f9e8d7c-1111-4222-8333-444455556666");
	expect(attrs["network.protocol.name"]).toBe("http");
	expect(attrs["cloudflare.ray_id"]).toBe(listed.rayId);
	expect(attrs["faas.invocation_id"]).toBe(listed.invocationId);
	expect(attrs["url.path"]).toBe("/repos/:id/stars");
	expect(events[0]!.attributes["exception.type"]).toBe("SyntaxError");
	expect(events[0]!.attributes["exception.message"]).toBe("bad json for [email] cookie=[redacted]");
	expect("exception.stacktrace" in events[0]!.attributes).toBe(false);
	expect("db.statement" in events[0]!.attributes).toBe(false);

	for (const forbidden of [
		"jane.doe@example.com",
		"203.0.113.77",
		"s3cr3t-session-cookie",
		"SECRET_SQL_VALUE",
		"SECRET_STACK",
		"http.request.header",
		"db.statement",
		"kv.key",
		"r2.key",
		"url.full",
		"url.query",
		"client.address",
		"network.peer.address",
		"net.peer.ip",
		"user_agent.original",
	]) {
		expect(storedJson).not.toContain(forbidden);
	}

	// Sink outage on mixed batch must return 503 with ZERO contradictory status: 200 unlisted_worker logs.
	const outageLogs: string[] = [];
	const infoSpy = spyOn(console, "info").mockImplementation((msg) => void outageLogs.push(String(msg)));
	const errSpy = spyOn(console, "error").mockImplementation((msg) => void outageLogs.push(String(msg)));
	let outageRes: Response;
	try {
		outageRes = await postCf(mixed, "new-secret-token", "application/json", {
			...env,
			SPANS: { send: async () => { throw new Error("sink down"); } },
		});
	} finally {
		infoSpy.mockRestore();
		errSpy.mockRestore();
	}
	expect(outageRes.status).toBe(503);
	const parsedOutageLogs = outageLogs.map((l) => JSON.parse(l) as DiagnosticLog);
	expect(parsedOutageLogs.some((l) => l.status === 200 && l.reason === "unlisted_worker")).toBe(false);
	expect(parsedOutageLogs.some((l) => l.status === 503)).toBe(true);
});

test("cf-otlp accepts empty {} and drops synthetic preflight test spans with 200 {} and zero sink calls", async () => {
	const sendCalls: number[] = [];
	const baseEnv = setup({
		CF_WORKER_PROJECTS: {},
		CF_OTLP_TOKENS: JSON.stringify(["cf-preflight-secret"]),
		SPANS: {
			send: async (batch) => {
				sendCalls.push(batch.length);
			},
		},
	}).env;

	const postCf = (body: unknown, overrideEnv = baseEnv, tok = "cf-preflight-secret") =>
		ingestOtlp(
			new Request("https://telemetry.rawkode.tools/v1/traces", {
				method: "POST",
				headers: { "x-cf-telemetry-token": tok, "content-type": "application/json" },
				body: typeof body === "string" ? body : JSON.stringify(body),
			}),
			overrideEnv,
		);

	// Empty proto3-JSON {} handshake -> 200 {}, zero sink calls.
	const emptyLogs: string[] = [];
	const emptySpy = spyOn(console, "info").mockImplementation((msg) => void emptyLogs.push(String(msg)));
	let emptyRes: Response;
	try {
		emptyRes = await postCf({});
	} finally {
		emptySpy.mockRestore();
	}
	expect(emptyRes.status).toBe(200);
	expect(emptyRes.headers.get("content-type")).toBe("application/json");
	expect(await emptyRes.json()).toEqual({});
	expect(sendCalls).toHaveLength(0);
	expect(emptyLogs.map((l) => JSON.parse(l) as DiagnosticLog)).toEqual([
		expect.objectContaining({
			project: "cf-otlp",
			status: 200,
			reason: "handshake",
			rows: 0,
			dropped: 0,
		}),
	]);

	// Synthetic Cloudflare preflight test span against both empty and populated CF_WORKER_PROJECTS.
	const preflightSpan = {
		resourceSpans: [
			{
				resource: {
					attributes: [{ key: "service.name", value: { stringValue: "cf-preflight-probe" } }],
				},
				scopeSpans: [
					{
						spans: [
							{
								traceId: "11111111111111111111111111111111",
								spanId: "2222222222222222",
								name: "Hello from Cloudflare (basin-traces)",
								startTimeUnixNano: String(BigInt(Date.now()) * 1_000_000n),
								endTimeUnixNano: String(BigInt(Date.now() + 1) * 1_000_000n),
							},
						],
					},
				],
			},
		],
	};

	const workerConfigs: Array<Readonly<Record<string, string>>> = [
		{},
		{ "star-catcher": "star-catcher" },
	];
	for (const workerProjects of workerConfigs) {
		const logs: string[] = [];
		const spy = spyOn(console, "info").mockImplementation((msg) => void logs.push(String(msg)));
		let res: Response;
		try {
			res = await postCf(preflightSpan, { ...baseEnv, CF_WORKER_PROJECTS: workerProjects });
		} finally {
			spy.mockRestore();
		}
		expect(res.status).toBe(200);
		expect(res.headers.get("content-type")).toBe("application/json");
		expect(await res.json()).toEqual({});
		expect(sendCalls).toHaveLength(0);
		expect(logs.map((l) => JSON.parse(l) as DiagnosticLog)).toEqual([
			expect.objectContaining({
				project: "unknown",
				status: 200,
				reason: "unlisted_worker",
				rows: 0,
				dropped: 1,
			}),
		]);
		expect(logs.join("\n")).not.toContain("cf-preflight-probe");
		expect(logs.join("\n")).not.toContain("Hello from Cloudflare");
	}

	// Malformed resourceSpans and unknown non-empty objects stay 400; bad token stays 401; /v1/metrics stays 403.
	expect((await postCf({ resourceSpans: "bad" })).status).toBe(400);
	expect((await postCf({ content: "test" })).status).toBe(400);
	expect((await postCf({}, baseEnv, "wrong-secret")).status).toBe(401);
	expect(
		(
			await ingestOtlp(
				new Request("https://telemetry.rawkode.tools/v1/metrics", {
					method: "POST",
					headers: { "x-cf-telemetry-token": "cf-preflight-secret", "content-type": "application/json" },
					body: JSON.stringify({ resourceMetrics: [] }),
				}),
				baseEnv,
			)
		).status,
	).toBe(403);
	expect(sendCalls).toHaveLength(0);
});

test("hostile ToPrimitive JSON objects never throw or trigger 503 in OTLP paths", async () => {
	const hostile = { toString: 1, valueOf: 2 };
	const nullProto = Object.create(null) as Record<string, unknown>;
	nullProto.a = 1;
	const now = Date.now();
	const body = {
		resourceSpans: [
			{
				resource: { attributes: [{ key: "service.name", value: { stringValue: hostile } }] },
				scopeSpans: [
					{
						spans: [
							{
								traceId: hostile,
								spanId: nullProto,
								parentSpanId: hostile,
								name: hostile,
								kind: hostile,
								startTimeUnixNano: hostile,
								endTimeUnixNano: nullProto,
								status: { code: hostile, message: hostile },
							},
						],
					},
				],
			},
		],
	};
	expect(spanRows(body, "tartan", now).dropped).toBe(1);
	expect(cfSpanRows(body, { "star-catcher": "star-catcher" }, now).unlistedWorkers).toBe(1);
	expect((await metricRows({ resourceMetrics: [{ resource: hostile, scopeMetrics: [{ scope: { name: hostile }, metrics: [{ name: hostile, sum: { dataPoints: [{ asInt: hostile, timeUnixNano: nullProto }] } }] }] }] }, "tartan", now)).dropped).toBe(1);
});

test("Task 7.1: /v1/metrics enforces mutual exclusivity and rejects cf-otlp tokens", async () => {
	const cfToken = "cf-metrics-test-token";
	const pubKey = "a".repeat(32);
	const { env } = setup({
		CF_WORKER_PROJECTS: { "star-catcher": "star-catcher" },
		CF_OTLP_TOKENS: JSON.stringify([cfToken]),
		PUBLIC_PROJECTS: [
			{
				project: "cuenv-cli",
				sentry_project_id: "2",
				keys: [{ id: "k", value: pubKey, active: true }],
				signals: ["traces"],
				allow_browser: false,
				origins: [],
			},
		],
	});
	const oidcTok = await token();
	const conflicts: Array<Record<string, string>> = [
		{ authorization: `Bearer ${oidcTok}`, "x-cf-telemetry-token": cfToken },
		{ authorization: `Bearer ${oidcTok}`, "x-telemetry-key": pubKey },
		{ "x-cf-telemetry-token": cfToken, "x-telemetry-key": pubKey },
	];
	for (const headers of conflicts) {
		expect(
			(
				await ingestOtlp(
					new Request("https://telemetry.rawkode.tools/v1/metrics", {
						method: "POST",
						headers: { "content-type": "application/json", ...headers },
						body: "{}",
					}),
					env,
				)
			).status,
		).toBe(401);
	}
	expect(
		(
			await ingestOtlp(
				new Request("https://telemetry.rawkode.tools/v1/metrics", {
					method: "POST",
					headers: { "x-cf-telemetry-token": cfToken, "content-type": "application/json" },
					body: "{}",
				}),
				env,
			)
		).status,
	).toBe(403);
	expect(
		(
			await ingestOtlp(
				new Request("https://telemetry.rawkode.tools/v1/metrics", {
					method: "POST",
					headers: { "x-cf-telemetry-token": "wrong-token", "content-type": "application/json" },
					body: "{}",
				}),
				env,
			)
		).status,
	).toBe(401);
});
