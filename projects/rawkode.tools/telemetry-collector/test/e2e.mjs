// The real SDK, the real star-catcher module and the real collector, running
// in workerd. A Worker throws and logs with seeded personal data; every row
// that reaches the sink is checked for it.
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { gzipSync } from "node:zlib";
import { build } from "esbuild";
import { exportJWK, generateKeyPair, SignJWT } from "jose";
import { Miniflare } from "miniflare";

import { buildCloudflareOtlpFixture, buildCuenvTraceFixture } from "./otlp-proto-encoder.ts";

const config = JSON.parse(readFileSync("wrangler.jsonc", "utf8").replace(/^\s*\/\/.*$/gm, ""));
assert.equal(config.workers_dev, false);
assert.equal(config.preview_urls, false);
assert.deepEqual(config.routes, [{ pattern: "telemetry.rawkode.tools", custom_domain: true }]);

// Phase 3/4 config invariants: 4 unique ratelimit namespace IDs and dedicated tartan-errors issuer.
const rateLimitIds = (config.ratelimits ?? []).map((r) => r.namespace_id);
assert.equal(rateLimitIds.length, 4, "expected 4 ratelimit bindings");
assert.equal(new Set(rateLimitIds).size, 4, "ratelimit namespace_ids must be unique");
assert.deepEqual(
	config.ratelimits.map((r) => r.name),
	["QUOTA", "PUBLIC_IP_QUOTA", "PUBLIC_PROJECT_QUOTA", "PUBLIC_IP_GLOBAL_QUOTA"],
);
const tartanTelemetryIssuer = config.vars.OTLP_ISSUERS.find((i) => i.subjects.includes("tartan-telemetry"));
const tartanErrorsIssuer = config.vars.OTLP_ISSUERS.find((i) => i.subjects.includes("tartan-errors"));
assert(tartanTelemetryIssuer && !tartanTelemetryIssuer.signals?.includes("errors"));
assert(tartanErrorsIssuer && tartanErrorsIssuer.signals?.includes("errors"));

// Task 2.1: anti-recursion and bounded self-observability checks.
const serviceBindings = config.services ?? [];
assert(
	!serviceBindings.some((s) => s.binding === "TELEMETRY"),
	"collector must not declare a TELEMETRY service binding",
);
assert.equal(config.observability?.enabled, true);
assert.equal(config.observability?.logs?.enabled, true);
assert.equal(config.observability?.logs?.persist, true);
assert.equal(config.observability?.logs?.invocation_logs, false);
assert.deepEqual(config.observability?.logs?.destinations, []);
assert.equal(config.observability?.traces?.enabled, true);
assert.equal(config.observability?.traces?.persist, true);
assert(
	config.observability?.traces?.head_sampling_rate > 0 &&
		config.observability?.traces?.head_sampling_rate <= 0.05,
	"collector trace head_sampling_rate must be bounded (<= 0.05)",
);
assert.deepEqual(config.observability?.traces?.destinations, []);
assert.equal(config.observability?.issues?.enabled, true);
for (const file of readdirSync("src")) {
	if (!file.endsWith(".ts")) continue;
	const source = readFileSync(`src/${file}`, "utf8");
	assert(!source.includes("withTelemetry"), `${file} must not import or use withTelemetry`);
	assert(
		!/from\s+["']@rawkodeacademy\/worker-telemetry["']/.test(source),
		`${file} may only import @rawkodeacademy/worker-telemetry/scrub`,
	);
}

const secrets = [
	"jane.doe@example.com",
	"203.0.113.77",
	"hunter2hunter2",
	"s3cr3t-session-cookie",
	"super-secret-jwt-token-xyz",
];
const rows = { errors: [], logs: [], metrics: [], spans: [] };
const outbound = [];
const runtimeLogs = [];
let starsMode = "rate-limit";

const ERROR_COLUMNS = [
	"event_id", "project", "environment", "release", "platform", "level", "handled",
	"occurred_at", "received_at", "exception_type", "exception_value", "fingerprint",
	"trace_id", "span_id", "service", "http_status", "method", "url_path", "frames",
].sort();

async function bundle(contents, resolveDir) {
	return (
		await build({
			stdin: { contents, resolveDir, loader: "ts" },
			bundle: true,
			write: false,
			format: "esm",
			platform: "browser",
			conditions: ["workerd", "worker", "browser"],
			external: ["cloudflare:workers", "node:*", "cloudflare:*"],
		})
	).outputFiles[0].text;
}

const flags = ["nodejs_compat"];
const date = "2025-05-01";

const producerScript = await bundle(
	`import { withTelemetry } from "@rawkodeacademy/worker-telemetry";
export default withTelemetry({
	async fetch(request) {
		const url = new URL(request.url);
		console.error("lookup failed for ${secrets[0]} from ${secrets[1]} password=${secrets[2]}");
		if (url.pathname.startsWith("/boom")) {
			throw new TypeError("bad input ${secrets[0]} at https://x.test/a?cookie=${secrets[3]}");
		}
		return new Response("ok");
	},
});`,
	process.cwd(),
);
const starsScript = await bundle(
	`import stars from "${new URL("../star-catcher/src/index.ts", `file://${process.cwd()}/`).pathname}";
export default {
	fetch: async (request, env, ctx) => {
		const failMode = request.headers.get("x-test-fail");
		if (failMode === "fetch-reject") {
			const origFetch = globalThis.fetch;
			globalThis.fetch = async () => {
				throw new Error("fetch failed for ${secrets[0]} from ${secrets[1]} password=${secrets[2]}");
			};
			try {
				await stars.scheduled({ scheduledTime: Date.now(), cron: "0 6 * * *" }, env, ctx);
			} finally {
				globalThis.fetch = origFetch;
			}
			return new Response("done");
		}
		await stars.scheduled({ scheduledTime: Date.now(), cron: "0 6 * * *" }, env, ctx);
		return new Response("done");
	},
	scheduled: stars.scheduled,
};`,
	process.cwd(),
);
const collectorScript = await bundle(
	`export { Ingest, default } from "${new URL(config.main, `file://${process.cwd()}/`).pathname}";`,
	process.cwd(),
);

// The forge's key set, served as the forge serves it.
const signing = await generateKeyPair("ES256");
const [issuer] = config.vars.OTLP_ISSUERS;
const jwks = { keys: [{ ...(await exportJWK(signing.publicKey)), kid: "k", alg: "ES256" }] };
const cuenvKey = "a".repeat(32);
const browserKey = "b".repeat(32);
const browserOrigin = "https://app.rawkode.academy";
const cfToken = "cf-e2e-test-token-value";
const collectorBindings = {
	...config.vars,
	PUBLIC_PROJECTS: [
		{
			project: "cuenv-cli",
			sentry_project_id: "2",
			keys: [{ id: "cuenv-1", value: cuenvKey, active: true }],
			signals: ["traces"],
			allow_browser: false,
			origins: [],
		},
		{
			project: "academy-web",
			sentry_project_id: "3",
			keys: [{ id: "web-1", value: browserKey, active: true }],
			signals: ["errors", "traces"],
			allow_browser: true,
			origins: [browserOrigin],
		},
	],
	IP_HASH_SALT: "e2e-ip-hash-salt",
	CF_WORKER_PROJECTS: { "star-catcher": "star-catcher" },
	CF_OTLP_TOKENS: JSON.stringify([cfToken]),
};

const props = (project) => ({
	name: "collector",
	entrypoint: "Ingest",
	props: { project },
});

const mf = new Miniflare({
	handleRuntimeStdio: (stdout, stderr) => {
		const collect = (stream) => {
			let buf = "";
			stream.setEncoding("utf8");
			stream.on("data", (chunk) => {
				buf += chunk;
				const lines = buf.split("\n");
				buf = lines.pop() ?? "";
				for (const line of lines) {
					if (line.trim()) runtimeLogs.push(line);
				}
			});
			stream.on("end", () => {
				if (buf.trim()) runtimeLogs.push(buf);
			});
		};
		collect(stdout);
		collect(stderr);
	},
	workers: [
		{
			name: "boom",
			modules: true,
			compatibilityDate: date,
			compatibilityFlags: flags,
			script: producerScript,
			bindings: {
				ENVIRONMENT: "staging",
				CF_VERSION_METADATA: { id: "0f9e8d7c-1111-4222-8333-444455556666" },
			},
			serviceBindings: {
				TELEMETRY: props("boom-test"),
			},
			outboundService: async (request) => {
				outbound.push(request.url);
				return new Response("{}");
			},
		},
		{
			name: "stars",
			modules: true,
			compatibilityDate: date,
			compatibilityFlags: flags,
			script: starsScript,
			serviceBindings: {
				TELEMETRY: props("star-catcher"),
				ANALYTICS: async () => new Response("{}"),
			},
			outboundService: async () =>
				starsMode === "invalid-json"
					? new Response("not-json", {
							status: 200,
							headers: { "content-type": "application/json" },
						})
					: new Response("rate limited", { status: 403 }),
		},
		{
			name: "collector",
			modules: true,
			compatibilityDate: config.compatibility_date,
			compatibilityFlags: flags,
			script: collectorScript,
			ratelimits: {
				QUOTA: { namespace_id: "1234", simple: { limit: 100, period: 60 } },
				PUBLIC_IP_QUOTA: { namespace_id: "1235", simple: { limit: 20, period: 60 } },
				PUBLIC_PROJECT_QUOTA: { namespace_id: "1236", simple: { limit: 60, period: 60 } },
				PUBLIC_IP_GLOBAL_QUOTA: { namespace_id: "1237", simple: { limit: 40, period: 60 } },
			},
			serviceBindings: {
				ERRORS: { name: "sink", entrypoint: "Errors" },
				LOGS: { name: "sink", entrypoint: "Logs" },
				METRICS: { name: "sink", entrypoint: "Metrics" },
				SPANS: { name: "sink", entrypoint: "Spans" },
			},
			bindings: collectorBindings,
			outboundService: async (request) =>
				request.url === issuer.jwks_uri ? Response.json(jwks) : new Response(null, { status: 404 }),
		},
		{
			name: "browser-client",
			modules: true,
			compatibilityDate: date,
			script: `export default {
				fetch(request, env) {
					const headers = new Headers(request.headers);
					const testOrigin = headers.get("x-test-origin");
					if (testOrigin) {
						headers.delete("x-test-origin");
						headers.set("origin", testOrigin);
					}
					return env.COLLECTOR.fetch(new Request(request.url, {
						method: request.method,
						headers,
						body: request.method === "GET" || request.method === "HEAD" ? undefined : request.body,
					}));
				}
			}`,
			serviceBindings: { COLLECTOR: "collector" },
		},
		{
			name: "sink",
			modules: true,
			compatibilityDate: date,
			script: `import {WorkerEntrypoint} from "cloudflare:workers";
export class Errors extends WorkerEntrypoint { async send(batch){ await this.env.RECORD.fetch("https://r.invalid/errors",{method:"POST",body:JSON.stringify(batch)}) } }
export class Logs extends WorkerEntrypoint { async send(batch){ await this.env.RECORD.fetch("https://r.invalid/logs",{method:"POST",body:JSON.stringify(batch)}) } }
export class Metrics extends WorkerEntrypoint { async send(batch){ await this.env.RECORD.fetch("https://r.invalid/metrics",{method:"POST",body:JSON.stringify(batch)}) } }
export class Spans extends WorkerEntrypoint { async send(batch){ await this.env.RECORD.fetch("https://r.invalid/spans",{method:"POST",body:JSON.stringify(batch)}) } }
export default { fetch(){ return new Response() } }`,
			serviceBindings: {
				RECORD: async (request) => {
					const body = await request.json();
					rows[new URL(request.url).pathname.slice(1)].push(...body);
					return new Response();
				},
			},
		},
	],
});

async function until(check) {
	for (let n = 0; n < 200 && !check(); n++)
		await new Promise((resolve) => setTimeout(resolve, 25));
}

try {
	// Run star-catcher, /status, and OTLP BEFORE boom (whose own console.error
	// intentionally logs raw secrets[0..2] to workerd stdio) so we can assert
	// zero seeded secrets appear anywhere in raw runtime stdio for those flows.
	const stars = await mf.getWorker("stars");
	await stars.fetch("https://local.invalid/").then((r) => r.text()).catch((e) => console.log("STARS", e.stack));
	await until(() => rows.logs.some((r) => r.value.project === "star-catcher"));

	// Task 1.2a: genuine uncaught SyntaxError in unmodified star-catcher via invalid JSON outboundService.
	starsMode = "invalid-json";
	await stars.fetch("https://local.invalid/").then(
		() => assert.fail("star-catcher should have thrown on invalid JSON"),
		() => {},
	);
	await until(() =>
		rows.errors.some((r) => r.value.project === "star-catcher" && r.value.exception_type === "SyntaxError"),
	);

	// Task 1.2b: uncaught fetch rejection carrying seeded secrets[0..2] straight through
	// unmodified star-catcher -> scrubEvent -> collector errorRow.
	starsMode = "rate-limit";
	await stars.fetch("https://local.invalid/", { headers: { "x-test-fail": "fetch-reject" } }).then(
		() => assert.fail("star-catcher should have thrown on fetch rejection"),
		() => {},
	);
	await until(() => rows.errors.filter((r) => r.value.project === "star-catcher").length >= 2);

	// 3. The collector rejects unauthenticated, malformed :id, and /v1/logs requests.
	const collector = await mf.getWorker("collector");
	assert.equal((await collector.fetch("https://c.invalid/api/1/envelope/", { method: "POST", body: "{}" })).status, 401);
	assert.equal((await collector.fetch("https://c.invalid/api/0/envelope/", { method: "POST", body: "{}" })).status, 404);
	assert.equal((await collector.fetch("https://c.invalid/api/02/envelope/", { method: "POST", body: "{}" })).status, 404);
	assert.equal((await collector.fetch("https://c.invalid/api/abc/envelope/", { method: "POST", body: "{}" })).status, 404);
	assert.equal((await collector.fetch("https://telemetry.rawkode.tools/v1/logs", { method: "POST", body: "{}" })).status, 404);

	// Task 2.1: live /status check in workerd.
	const statusRes = await collector.fetch("https://telemetry.rawkode.tools/status");
	assert.equal(statusRes.status, 200);
	assert.equal(statusRes.headers.get("content-type"), "application/json");
	assert.equal(statusRes.headers.get("cache-control"), "no-store");
	assert.deepEqual(await statusRes.json(), { status: "ok" });
	assert.equal((await collector.fetch("https://telemetry.rawkode.tools/status", { method: "POST" })).status, 405);

	// 4. OpenTelemetry comes in with the forge's own token, and not without.
	const token = await new SignJWT({})
		.setProtectedHeader({ alg: "ES256", kid: "k" })
		.setIssuer(issuer.issuer)
		.setSubject(issuer.subjects[0])
		.setAudience("https://telemetry.rawkode.tools")
		.setIssuedAt()
		.setExpirationTime("5m")
		.sign(signing.privateKey);
	const errorsToken = await new SignJWT({})
		.setProtectedHeader({ alg: "ES256", kid: "k" })
		.setIssuer(issuer.issuer)
		.setSubject("tartan-errors")
		.setAudience("https://telemetry.rawkode.tools")
		.setIssuedAt()
		.setExpirationTime("5m")
		.sign(signing.privateKey);
	const post = (authorization, extraHeaders = {}) =>
		collector.fetch("https://telemetry.rawkode.tools/v1/metrics", {
			method: "POST",
			headers: { authorization, "content-type": "application/json", "content-encoding": "gzip", ...extraHeaders },
			body: gzipSync(
				JSON.stringify({
					resourceMetrics: [
						{
							scopeMetrics: [
								{
									metrics: [
										{ name: "up", gauge: { dataPoints: [{ asInt: "1", timeUnixNano: `${Date.now()}000000` }] } },
									],
								},
							],
						},
					],
				}),
			),
		});
	assert.equal(
		(await post(`Bearer ${secrets[4]}`, { cookie: `sid=${secrets[3]}` })).status,
		401,
	);
	assert.equal((await post(`Bearer ${token}`)).status, 200);
	assert.equal(rows.metrics.length, 1);
	assert.equal(rows.metrics[0].value.project, "tartan");

	// Phase 3 in workerd: OIDC tartan-errors (502, span_id, service, Rust frames) joined to OIDC trace.
	const joinedTraceId = "55556666777788889999aaaabbbbcccc";
	const joinedSpanId = "1234567890abcdef";
	const oidcTraceRes = await collector.fetch("https://telemetry.rawkode.tools/v1/traces", {
		method: "POST",
		headers: { authorization: `Bearer ${token}`, "content-type": "application/json" },
		body: JSON.stringify({
			resourceSpans: [
				{
					resource: { attributes: [{ key: "service.name", value: { stringValue: "tartan-gateway" } }] },
					scopeSpans: [
						{
							spans: [
								{
									traceId: joinedTraceId,
									spanId: joinedSpanId,
									name: "GET /api/check",
									startTimeUnixNano: `${Date.now() - 100}000000`,
									endTimeUnixNano: `${Date.now() - 50}000000`,
									status: { code: 2 },
								},
							],
						},
					],
				},
			],
		}),
	});
	assert.equal(oidcTraceRes.status, 200);
	const oidcErrId = "777788889999aaaabbbbccccddddeeee";
	const oidcErrEnv =
		JSON.stringify({ event_id: oidcErrId }) +
		"\n" +
		JSON.stringify({ type: "event" }) +
		"\n" +
		JSON.stringify({
			event_id: oidcErrId,
			platform: "rust",
			environment: "staging",
			contexts: {
				service: { name: "tartan-gateway" },
				response: { status_code: 502 },
				trace: { trace_id: joinedTraceId, span_id: joinedSpanId },
			},
			exception: {
				values: [
					{
						type: "BadGateway",
						value: `upstream failed for ${secrets[0]}`,
						stacktrace: { frames: [{ function: "<tartan::Layer as tower::Service<Req>>::call", in_app: true }] },
					},
				],
			},
		});
	assert.equal(
		(
			await collector.fetch("https://telemetry.rawkode.tools/api/1/envelope/", {
				method: "POST",
				headers: { authorization: `Bearer ${token}`, "content-type": "text/plain" },
				body: oidcErrEnv,
			})
		).status,
		403,
	);
	const oidcErrRes = await collector.fetch("https://telemetry.rawkode.tools/api/1/envelope/", {
		method: "POST",
		headers: {
			authorization: `Bearer ${errorsToken}`,
			"content-type": "application/x-sentry-envelope",
			"content-encoding": "gzip",
		},
		body: gzipSync(oidcErrEnv),
	});
	assert.equal(oidcErrRes.status, 202);
	assert.deepEqual(await oidcErrRes.json(), { id: oidcErrId });

	// Phase 4 in workerd: uncompressed cuenv protobuf trace + browser OPTIONS/POST CORS.
	const cuenv = buildCuenvTraceFixture(Date.now());
	const cuenvRes = await collector.fetch("https://telemetry.rawkode.tools/v1/traces", {
		method: "POST",
		headers: {
			"x-telemetry-key": cuenvKey,
			"cf-connecting-ip": secrets[1],
			"content-type": "application/x-protobuf",
		},
		body: cuenv.bytes,
	});
	assert.equal(cuenvRes.status, 200);
	assert.equal(cuenvRes.headers.get("content-type"), "application/x-protobuf");
	assert.equal((await cuenvRes.arrayBuffer()).byteLength, 0);

	// Use an in-workerd caller worker for Origin requests so Miniflare's
	// loopback CSRF proxy does not intercept browser Origin headers.
	const browserClient = await mf.getWorker("browser-client");
	const corsErrOpt = await browserClient.fetch("https://telemetry.rawkode.tools/api/3/envelope/", {
		method: "OPTIONS",
		headers: { "x-test-origin": browserOrigin },
	});
	assert.equal(corsErrOpt.status, 204);
	assert.equal(corsErrOpt.headers.get("access-control-allow-origin"), browserOrigin);
	assert.equal(corsErrOpt.headers.get("vary"), "Origin");

	const corsTraceOpt = await browserClient.fetch("https://telemetry.rawkode.tools/v1/traces", {
		method: "OPTIONS",
		headers: { "x-test-origin": browserOrigin },
	});
	assert.equal(corsTraceOpt.status, 204);
	assert.equal(corsTraceOpt.headers.get("access-control-allow-origin"), browserOrigin);

	const webErrId = "88889999aaaabbbbccccddddeeeeffff";
	const webErrRes = await browserClient.fetch("https://telemetry.rawkode.tools/api/3/envelope/", {
		method: "POST",
		headers: {
			"x-sentry-auth": `Sentry sentry_key=${browserKey}`,
			"cf-connecting-ip": secrets[1],
			"x-test-origin": browserOrigin,
			"content-type": "text/plain",
		},
		body:
			JSON.stringify({}) +
			"\n" +
			JSON.stringify({ type: "event" }) +
			"\n" +
			JSON.stringify({
				event_id: webErrId,
				exception: { values: [{ type: "Error", value: `browser fail ${secrets[0]}` }] },
			}),
	});
	assert.equal(webErrRes.status, 202);
	assert.equal(webErrRes.headers.get("access-control-allow-origin"), browserOrigin);
	assert.equal(webErrRes.headers.get("vary"), "Origin");

	// Phase 4 refusals in workerd: public /v1/metrics 403, missing IP 403, gzip bomb 413, compressed-over-cap 413.
	assert.equal(
		(
			await collector.fetch("https://telemetry.rawkode.tools/v1/metrics", {
				method: "POST",
				headers: { "x-telemetry-key": cuenvKey, "content-type": "application/json" },
				body: "{}",
			})
		).status,
		403,
	);
	assert.equal(
		(
			await collector.fetch("https://telemetry.rawkode.tools/v1/traces", {
				method: "POST",
				headers: { "x-telemetry-key": cuenvKey, "content-type": "application/json" },
				body: "{}",
			})
		).status,
		403,
	);
	const gzBomb = gzipSync(Buffer.alloc(300 * 1024, 65));
	assert.equal(
		(
			await collector.fetch("https://telemetry.rawkode.tools/v1/traces", {
				method: "POST",
				headers: {
					"x-telemetry-key": cuenvKey,
					"cf-connecting-ip": secrets[1],
					"content-type": "application/json",
					"content-encoding": "gzip",
				},
				body: gzBomb,
			})
		).status,
		413,
	);
	const rawNoisy = new Uint8Array(140 * 1024);
	for (let off = 0; off < rawNoisy.byteLength; off += 65536) {
		crypto.getRandomValues(rawNoisy.subarray(off, Math.min(off + 65536, rawNoisy.byteLength)));
	}
	const noisy = gzipSync(Buffer.from(rawNoisy));
	assert.equal(
		(
			await collector.fetch("https://telemetry.rawkode.tools/v1/traces", {
				method: "POST",
				headers: {
					"x-telemetry-key": cuenvKey,
					"cf-connecting-ip": secrets[1],
					"content-type": "application/json",
					"content-encoding": "gzip",
				},
				body: noisy,
			})
		).status,
		413,
	);

	// Phase 5 in workerd: cf-otlp handshakes ({} and {"resourceSpans": []}), synthetic preflight span, mixed batch + allowlist scrubbing.
	const cfEmptyObj = await collector.fetch("https://telemetry.rawkode.tools/v1/traces", {
		method: "POST",
		headers: { "x-cf-telemetry-token": cfToken, "content-type": "application/json" },
		body: "{}",
	});
	assert.equal(cfEmptyObj.status, 200);
	assert.equal(cfEmptyObj.headers.get("content-type"), "application/json");
	assert.deepEqual(await cfEmptyObj.json(), {});
	const cfHandshake = await collector.fetch("https://telemetry.rawkode.tools/v1/traces", {
		method: "POST",
		headers: { "x-cf-telemetry-token": cfToken, "content-type": "application/json" },
		body: JSON.stringify({ resourceSpans: [] }),
	});
	assert.equal(cfHandshake.status, 200);
	assert.deepEqual(await cfHandshake.json(), {});
	const cfPreflight = buildCloudflareOtlpFixture(Date.now(), { serviceName: "cf-preflight-probe" });
	cfPreflight.payload.resourceSpans[0].scopeSpans[0].spans[0].name = "Hello from Cloudflare (basin-traces)";
	const cfPreflightRes = await collector.fetch("https://telemetry.rawkode.tools/v1/traces", {
		method: "POST",
		headers: { "x-cf-telemetry-token": cfToken, "content-type": "application/json" },
		body: JSON.stringify(cfPreflight.payload),
	});
	assert.equal(cfPreflightRes.status, 200);
	assert.equal(cfPreflightRes.headers.get("content-type"), "application/json");
	assert.deepEqual(await cfPreflightRes.json(), {});
	const cfListed = buildCloudflareOtlpFixture(Date.now(), {
		serviceName: "star-catcher",
		email: secrets[0],
		clientIp: secrets[1],
		cookie: secrets[3],
		secret: secrets[2],
	});
	const cfUnlisted = buildCloudflareOtlpFixture(Date.now(), { serviceName: "rogue-unlisted-worker" });
	const cfMixedRes = await collector.fetch("https://telemetry.rawkode.tools/v1/traces", {
		method: "POST",
		headers: { "x-cf-telemetry-token": cfToken, "content-type": "application/json" },
		body: JSON.stringify({ resourceSpans: [...cfListed.payload.resourceSpans, ...cfUnlisted.payload.resourceSpans] }),
	});
	assert.equal(cfMixedRes.status, 200);

	await until(() => runtimeLogs.some((l) => l.includes('"reason":"unauthorized"')));
	const preBoomStdio = runtimeLogs.join("\n");
	for (const secret of [...secrets, token, errorsToken, cfToken, "rogue-unlisted-worker", "cf-preflight-probe"]) {
		assert(!preBoomStdio.includes(secret), `${secret} leaked into star-catcher/collector runtime stdio`);
	}

	const boom = await mf.getWorker("boom");
	await boom
		.fetch("https://local.invalid/boom/12345?email=jane.doe@example.com")
		.then(
			() => assert.fail("the Worker should have thrown"),
			() => {},
		);
	await until(
		() =>
			rows.errors.some((r) => r.value.project === "boom-test") &&
			rows.logs.some((r) => r.value.project === "boom-test"),
	);

	// 1. boom-test, star-catcher (x2), tartan-errors, and academy-web produced exact 19-column error rows.
	assert.equal(rows.errors.length, 5, JSON.stringify(rows.errors));
	const error = rows.errors.find((r) => r.value.project === "boom-test")?.value;
	const starJsonError = rows.errors.find(
		(r) => r.value.project === "star-catcher" && r.value.exception_type === "SyntaxError",
	)?.value;
	const starFetchError = rows.errors.find(
		(r) => r.value.project === "star-catcher" && r.value.exception_type === "Error",
	)?.value;
	const tartanError = rows.errors.find((r) => r.value.project === "tartan")?.value;
	const webError = rows.errors.find((r) => r.value.project === "academy-web")?.value;
	assert(error, "missing boom-test error row");
	assert(starJsonError, "missing star-catcher SyntaxError row");
	assert(starFetchError, "missing star-catcher fetch-rejection Error row");
	assert(tartanError, "missing tartan OIDC error row");
	assert(webError, "missing academy-web public error row");
	assert.equal(tartanError.http_status, "502");
	assert.equal(tartanError.service, "tartan-gateway");
	assert.equal(tartanError.span_id, joinedSpanId);
	assert(rows.spans.some((s) => s.value.project === "tartan" && s.value.trace_id === tartanError.trace_id));
	assert(rows.spans.some((s) => s.value.project === "cuenv-cli" && s.value.trace_id === cuenv.traceId));
	assert(rows.spans.some((s) => s.value.project === "star-catcher" && JSON.parse(s.value.attributes)["network.protocol.name"] === "http"));
	assert(!rows.spans.some((s) => s.value.service === "rogue-unlisted-worker"));
	assert(!rows.spans.some((s) => s.value.service === "cf-preflight-probe"));
	assert.deepEqual(Object.keys(error).sort(), ERROR_COLUMNS);
	assert.deepEqual(Object.keys(starJsonError).sort(), ERROR_COLUMNS);
	assert.deepEqual(Object.keys(starFetchError).sort(), ERROR_COLUMNS);
	assert.equal(error.exception_type, "TypeError");
	assert.equal(error.environment, "staging");
	assert.equal(error.release, "0f9e8d7c-1111-4222-8333-444455556666");
	assert.match(error.exception_value, /^bad input \[email\] at https:\/\/x\.test\/a\?\[query\]$/);
	assert.match(error.fingerprint, /^[0-9a-f]{32}$/);
	assert.equal(error.url_path, "/boom/:id");
	assert(JSON.parse(error.frames).length > 0);
	for (const row of [starJsonError, starFetchError]) {
		assert.equal(row.handled, false);
		assert.equal(row.http_status, "");
		assert.equal(row.platform, "javascript");
		assert.equal(row.service, "");
		assert(JSON.parse(row.frames).length > 0);
	}
	assert(starFetchError.exception_value.includes("[email]"), starFetchError.exception_value);
	assert(starFetchError.exception_value.includes("[ip]"), starFetchError.exception_value);
	assert(starFetchError.exception_value.includes("password=[redacted]"), starFetchError.exception_value);

	// 2. console.error became log rows, for both Workers.
	const logs = rows.logs.map((r) => r.value);
	assert(
		logs.some(
			(l) =>
				l.project === "boom-test" &&
				l.level === "error" &&
				l.message.includes("[email]") &&
				l.release === "0f9e8d7c-1111-4222-8333-444455556666" &&
				l.environment === "staging",
		),
		JSON.stringify(logs),
	);
	assert(
		logs.some((l) => l.project === "star-catcher" && /GitHub API error/.test(l.message)),
		JSON.stringify(logs),
	);

	// Allow workerd stdio buffers to flush before inspecting diagnostic logs.
	await until(() => runtimeLogs.some((l) => l.includes('"project":"boom-test"')));
	const diagnosticLogs = [];
	for (const line of runtimeLogs) {
		try {
			const parsed = JSON.parse(line);
			if (parsed && typeof parsed === "object" && "surface" in parsed && "reason" in parsed) {
				diagnosticLogs.push(parsed);
			}
		} catch {
			// Ignore non-JSON runtime chatter.
		}
	}
	assert(diagnosticLogs.length > 0, `expected captured JSON diagnostic logs, got: ${runtimeLogs.join(" | ")}`);
	assert(
		diagnosticLogs.some((l) => l.project === "star-catcher" && l.status === 202),
		`missing star-catcher 202 diagnostic log: ${JSON.stringify(diagnosticLogs)}`,
	);
	assert(
		diagnosticLogs.some((l) => l.project === "unknown" && l.status === 401 && l.reason === "unauthorized"),
		`missing 401 unknown-project diagnostic log: ${JSON.stringify(diagnosticLogs)}`,
	);

	// 5. Nothing seeded (or JWT) reached the sink or any collector diagnostic log.
	const stored = JSON.stringify(rows);
	const collectorLogged = diagnosticLogs.map((l) => JSON.stringify(l)).join("\n");
	const allStdio = runtimeLogs.join("\n");
	for (const secret of [...secrets, token]) {
		assert(!stored.includes(secret), `${secret} leaked into rows`);
		assert(!collectorLogged.includes(secret), `${secret} leaked into collector diagnostic logs`);
	}
	for (const credential of [secrets[3], secrets[4], token]) {
		assert(!allStdio.includes(credential), `${credential} leaked into runtime stdio`);
	}

	console.log(
		`End to end: ${rows.errors.length} error, ${logs.length} log, ${rows.metrics.length} metric rows, ${diagnosticLogs.length} diagnostic logs, no seeded data stored or logged.`,
	);
} finally {
	await mf.dispose();
	void outbound;
}
