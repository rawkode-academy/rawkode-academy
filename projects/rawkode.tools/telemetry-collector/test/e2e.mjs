// The real SDK, the real star-catcher module and the real collector, running
// in workerd. A Worker throws and logs with seeded personal data; every row
// that reaches the sink is checked for it.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { gzipSync } from "node:zlib";
import { build } from "esbuild";
import { exportJWK, generateKeyPair, SignJWT } from "jose";
import { Miniflare } from "miniflare";

const config = JSON.parse(readFileSync("wrangler.jsonc", "utf8").replace(/^\s*\/\/.*$/gm, ""));
assert.equal(config.workers_dev, false);
assert.equal(config.preview_urls, false);
assert.deepEqual(config.routes, [{ pattern: "telemetry.rawkode.tools", custom_domain: true }]);

const secrets = [
	"jane.doe@example.com",
	"203.0.113.77",
	"hunter2hunter2",
	"s3cr3t-session-cookie",
];
const rows = { errors: [], logs: [], metrics: [], spans: [] };
const outbound = [];
const wire = [];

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

const props = (project) => ({
	name: "collector",
	entrypoint: "Ingest",
	props: { project },
});

const mf = new Miniflare({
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
			outboundService: async () => new Response("rate limited", { status: 403 }),
		},
		{
			name: "collector",
			modules: true,
			compatibilityDate: config.compatibility_date,
			compatibilityFlags: flags,
			script: collectorScript,
			ratelimits: {
				QUOTA: { namespace_id: "1234", simple: { limit: 100, period: 60 } },
			},
			serviceBindings: {
				ERRORS: { name: "sink", entrypoint: "Errors" },
				LOGS: { name: "sink", entrypoint: "Logs" },
				METRICS: { name: "sink", entrypoint: "Metrics" },
				SPANS: { name: "sink", entrypoint: "Spans" },
			},
			bindings: config.vars,
			outboundService: async (request) =>
				request.url === issuer.jwks_uri ? Response.json(jwks) : new Response(null, { status: 404 }),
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
	const boom = await mf.getWorker("boom");
	await boom
		.fetch("https://local.invalid/boom/12345?email=jane.doe@example.com")
		.then(
			() => assert.fail("the Worker should have thrown"),
			() => {},
		);
	await until(() => rows.errors.length >= 1 && rows.logs.length >= 1);

	const stars = await mf.getWorker("stars");
	await stars.fetch("https://local.invalid/").then((r) => r.text()).catch((e) => console.log("STARS", e.stack));
	await until(() => rows.logs.some((r) => r.value.project === "star-catcher"));

	// 1. An uncaught exception became one error row with its real message shape.
	assert.equal(rows.errors.length, 1, JSON.stringify(rows.errors));
	const error = rows.errors[0].value;
	assert.equal(error.project, "boom-test");
	assert.equal(error.exception_type, "TypeError");
	assert.equal(error.environment, "staging");
	assert.equal(error.release, "0f9e8d7c-1111-4222-8333-444455556666");
	assert.match(error.exception_value, /^bad input \[email\] at https:\/\/x\.test\/a\?\[query\]$/);
	assert.match(error.fingerprint, /^[0-9a-f]{32}$/);
	assert.equal(error.url_path, "/boom/:id");
	assert(JSON.parse(error.frames).length > 0);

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

	// 3. Nothing seeded reached the sink.
	const stored = JSON.stringify(rows);
	for (const secret of secrets) assert(!stored.includes(secret), `${secret} leaked`);

	// 4. The collector rejects callers without a project and public paths.
	const collector = await mf.getWorker("collector");
	assert.equal((await collector.fetch("https://c.invalid/api/1/envelope/", { method: "POST", body: "{}" })).status, 404);

	// 5. OpenTelemetry comes in with the forge's own token, and not without.
	const token = await new SignJWT({})
		.setProtectedHeader({ alg: "ES256", kid: "k" })
		.setIssuer(issuer.issuer)
		.setSubject(issuer.subjects[0])
		.setAudience("https://telemetry.rawkode.tools")
		.setIssuedAt()
		.setExpirationTime("5m")
		.sign(signing.privateKey);
	const post = (authorization) =>
		collector.fetch("https://telemetry.rawkode.tools/v1/metrics", {
			method: "POST",
			headers: { authorization, "content-type": "application/json", "content-encoding": "gzip" },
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
	assert.equal((await post("Bearer nope")).status, 401);
	assert.equal((await post(`Bearer ${token}`)).status, 200);
	assert.equal(rows.metrics.length, 1);
	assert.equal(rows.metrics[0].value.project, "tartan");

	console.log(
		`End to end: ${rows.errors.length} error and ${logs.length} log rows, no seeded data stored.`,
	);
} finally {
	await mf.dispose();
	void wire;
	void outbound;
}
