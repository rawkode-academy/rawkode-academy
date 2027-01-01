import { expect, spyOn, test } from "bun:test";
import { exportJWK, generateKeyPair, SignJWT, type JWK } from "jose";
import { audience, validatePublicProjects, type Issuer, type PublicProject } from "../src/auth";
import { ingest, ingestOtlp, type DiagnosticLog, type Env } from "../src/collector";
import { parse, read, Reject } from "../src/envelope";
import { errorRow, logRow } from "../src/rows";

const event_id = "b".repeat(32);
const trace_id = "c".repeat(32);
const json = JSON.stringify;

function envelope(items: Array<[object, object]>, header: object = {}) {
	return (
		json(header) +
		"\n" +
		items
			.map(([head, body]) => {
				const text = json(body);
				return json({ ...head, length: Buffer.byteLength(text) }) + "\n" + text;
			})
			.join("\n")
	);
}

const event = {
	event_id,
	timestamp: Date.now() / 1000,
	platform: "javascript",
	level: "error",
	environment: "production",
	release: "0f9e8d7c-1111-4222-8333-444455556666",
	contexts: { trace: { trace_id, span_id: "d".repeat(16) } },
	request: {
		method: "GET",
		url: "https://rawkode.link/go/12345?email=jane.doe@example.com",
		headers: { cookie: "SECRET" },
		cookies: { sid: "SECRET" },
	},
	user: { email: "jane.doe@example.com", ip_address: "203.0.113.77" },
	tags: { who: "SECRET" },
	extra: { token: "SECRET" },
	breadcrumbs: [{ message: "SECRET" }],
	exception: {
		values: [
			{
				type: "TypeError",
				value: "bad input jane.doe@example.com password=SECRET",
				mechanism: { type: "auto", handled: false },
				stacktrace: {
					frames: [
						{ filename: "/script-0", function: "run", lineno: 3, colno: 4, in_app: true, vars: { token: "SECRET" } },
					],
				},
			},
		],
	},
};

function setup(overrides: Partial<Env> = {}) {
	const rows = { errors: [] as any[], logs: [] as any[] };
	const env: Env = {
		QUOTA: { limit: async () => ({ success: true }) },
		ERRORS: { send: async (batch) => void rows.errors.push(...batch) },
		LOGS: { send: async (batch) => void rows.logs.push(...batch) },
		...overrides,
	};
	const post = (
		body: BodyInit | null,
		name: unknown = "star-catcher",
		init: RequestInit & { path?: string } = {},
	) =>
		ingest(
			new Request(`https://telemetry.invalid${init.path ?? "/api/1/envelope/"}`, {
				method: "POST",
				body,
				...init,
			}),
			env,
			name,
		);
	return { rows, env, post };
}

test("stores one error row from an allowlist and nothing else", async () => {
	const { rows, post } = setup();
	expect((await post(envelope([[{ type: "event" }, event]]))).status).toBe(202);
	expect(rows.errors).toHaveLength(1);
	const row = rows.errors[0].value;
	expect(row).toMatchObject({
		event_id,
		project: "star-catcher",
		environment: "production",
		exception_type: "TypeError",
		handled: false,
		trace_id,
		method: "GET",
		url_path: "/go/:id",
	});
	expect(row.exception_value).toBe("bad input [email] password=[redacted]");
	expect(row.fingerprint).toMatch(/^[0-9a-f]{32}$/);
	expect(JSON.stringify(rows)).not.toMatch(/SECRET|jane\.doe|203\.0\.113/);
	expect(Object.keys(row).sort()).toEqual(
		[
			"event_id", "project", "environment", "release", "platform", "level", "handled",
			"occurred_at", "received_at", "exception_type", "exception_value", "fingerprint",
			"trace_id", "span_id", "service", "http_status", "method", "url_path", "frames",
		].sort(),
	);
	expect(row.span_id).toBe("d".repeat(16));
	expect(row.service).toBe("");
	expect(row.http_status).toBe("");
	expect(row.platform).toBe("javascript");
});

test("a forged envelope cannot smuggle fields, types or odd labels", async () => {
	const { rows, post } = setup();
	const forged = {
		...event,
		environment: "prod\nINJECT",
		release: "x".repeat(200),
		level: "catastrophic",
		exception: { values: [{ type: "<script>", value: "ok", stacktrace: { frames: "SECRET" } }] },
		smuggled: "SECRET",
	};
	expect((await post(envelope([[{ type: "event" }, forged]]))).status).toBe(202);
	const row = rows.errors[0].value;
	expect(row).toMatchObject({ environment: "unknown", release: "unknown", level: "error", exception_type: "Error", frames: "[]" });
	expect(JSON.stringify(rows)).not.toContain("SECRET");
});

test("stores log rows with release and environment from attributes, scrubbed", async () => {
	const { rows, post } = setup();
	const logs = {
		items: [
			{
				timestamp: Date.now() / 1000,
				level: "warn",
				body: "retry for jane.doe@example.com token=SECRET",
				trace_id,
				attributes: {
					release: { value: "rel-1", type: "string" },
					environment: { value: "staging", type: "string" },
					repository: { value: "cuenv/cuenv", type: "string" },
					user_email: { value: "jane.doe@example.com", type: "string" },
				},
			},
		],
	};
	expect((await post(envelope([[{ type: "log", item_count: 1 }, logs]]))).status).toBe(202);
	expect(rows.logs).toHaveLength(1);
	const row = rows.logs[0].value;
	expect(row).toMatchObject({
		project: "star-catcher",
		level: "warn",
		release: "rel-1",
		environment: "staging",
		message: "retry for [email] token=[redacted]",
		trace_id,
		attributes: json({ repository: "cuenv/cuenv" }),
	});
	expect(JSON.stringify(rows)).not.toMatch(/SECRET|jane\.doe/);
});

test("the same log delivered twice gets the same id", async () => {
	const { rows, post } = setup();
	const at = Date.now() / 1000;
	const body = envelope([[{ type: "log" }, { items: [{ timestamp: at, level: "info", body: "hello" }] }]]);
	await post(body);
	await post(body);
	expect(rows.logs[0].value.log_id).toBe(rows.logs[1].value.log_id);
});

test("drops traces, sessions and attachments", async () => {
	const { rows, post } = setup();
	const body = envelope([
		[{ type: "transaction" }, { x: 1 }],
		[{ type: "session" }, { x: 1 }],
		[{ type: "event" }, event],
	]);
	expect((await post(body)).status).toBe(202);
	expect(rows.errors).toHaveLength(1);
	expect((await post(envelope([[{ type: "transaction" }, { x: 1 }]]))).status).toBe(422);
});

test("rejects bad callers and bad input before storing", async () => {
	const { rows, post } = setup();
	const ok = envelope([[{ type: "event" }, event]]);
	expect((await post(ok, null)).status).toBe(403);
	expect((await post(ok, "Bad Name")).status).toBe(403);
	expect((await post(ok, "star-catcher", { path: "/api/2/envelope/" })).status).toBe(404);
	expect((await post(ok, "star-catcher", { headers: { "content-encoding": "gzip" } })).status).toBe(415);
	expect((await post("not an envelope")).status).toBe(400);
	expect((await post(envelope([[{ type: "event" }, event], [{ type: "event" }, event]]))).status).toBe(400);
	expect((await post("x".repeat(262145))).status).toBe(413);
	expect(
		(
			await ingest(new Request("https://telemetry.invalid/api/1/envelope/"), setup().env, "star-catcher")
		).status,
	).toBe(405);
	expect(rows.errors).toHaveLength(0);
});

test("fails closed without bindings, throttles and reports pipeline outages", async () => {
	const ok = envelope([[{ type: "event" }, event]]);
	expect((await setup({ ERRORS: undefined }).post(ok)).status).toBe(503);
	expect((await setup({ LOGS: undefined }).post(ok)).status).toBe(503);
	expect((await setup({ QUOTA: undefined }).post(ok)).status).toBe(503);
	const throttled = await setup({ QUOTA: { limit: async () => ({ success: false }) } }).post(ok);
	expect(throttled.status).toBe(429);
	expect(throttled.headers.get("retry-after")).toBe("60");
	const down = setup({ ERRORS: { send: async () => { throw new Error("down"); } } });
	expect((await down.post(ok)).status).toBe(503);
});

test("caps log rows per envelope", async () => {
	const { rows, post } = setup();
	const items = Array.from({ length: 250 }, (_, n) => ({ timestamp: 1_900_000_000 + n, level: "info", body: `line ${n}` }));
	expect((await post(envelope([[{ type: "log" }, { items }]]))).status).toBe(202);
	expect(rows.logs).toHaveLength(200);
});

test("same error groups together, different message does not", async () => {
	const { rows, post } = setup();
	const variant = (value: string, id: string) => ({
		...event,
		event_id: id,
		exception: { values: [{ ...event.exception.values[0]!, value }] },
	});
	await post(envelope([[{ type: "event" }, variant("failed after 12 tries", "1".repeat(32))]]));
	await post(envelope([[{ type: "event" }, variant("failed after 99 tries", "2".repeat(32))]]));
	await post(envelope([[{ type: "event" }, variant("connection refused", "3".repeat(32))]]));
	const [a, b, c] = rows.errors.map((r) => r.value.fingerprint);
	expect(a).toBe(b);
	expect(a).not.toBe(c);
});

test("normalizes 19-column fields, UUIDs, platform, service, http_status, and release", async () => {
	const received = Date.now();
	const row = await errorRow(
		{
			event_id: "0F9E8D7C-1111-4222-8333-444455556666",
			platform: "rust",
			release: "cuenv@0.94.0+deadbeef",
			environment: "staging",
			contexts: {
				trace: {
					trace_id: "AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE",
					span_id: "0123456789ABCDEF",
				},
				service: { name: "tartan-gateway" },
				response: { status_code: 502 },
			},
			exception: { values: [{ type: "BadGateway", value: "upstream 502" }] },
		},
		"tartan",
		received,
	);
	expect(row).not.toBeNull();
	expect(row).toMatchObject({
		event_id: "0f9e8d7c111142228333444455556666",
		trace_id: "aaaaaaaabbbbccccddddeeeeeeeeeeee",
		span_id: "0123456789abcdef",
		platform: "rust",
		release: "cuenv@0.94.0+deadbeef",
		environment: "staging",
		service: "tartan-gateway",
		http_status: "502",
	});

	// All-zero event_id rejected; all-zero trace_id/span_id normalized to "".
	expect(
		await errorRow(
			{ event_id: "00000000-0000-0000-0000-000000000000", message: "zero" },
			"tartan",
			received,
		),
	).toBeNull();
	const zeroes = await errorRow(
		{
			event_id: "1".repeat(32),
			platform: "unknown-lang",
			release: "1.0..2",
			contexts: {
				trace: { trace_id: "0".repeat(32), span_id: "0".repeat(16) },
				service: { name: "BAD SERVICE" },
				response: { status_code: 99 },
			},
			message: "check",
		},
		"tartan",
		received,
	);
	expect(zeroes).toMatchObject({
		trace_id: "",
		span_id: "",
		platform: "other",
		release: "unknown",
		service: "",
		http_status: "",
	});

	for (const badStatus of [99, 600, 502.5, "502", null, undefined]) {
		const res = await errorRow(
			{ event_id: "1".repeat(32), contexts: { response: { status_code: badStatus } }, message: "x" },
			"tartan",
			received,
		);
		expect(res?.http_status).toBe("");
	}
	for (const okStatus of [100, 502, 599]) {
		const res = await errorRow(
			{ event_id: "1".repeat(32), contexts: { response: { status_code: okStatus } }, message: "x" },
			"tartan",
			received,
		);
		expect(res?.http_status).toBe(String(okStatus));
	}
	for (const badRelease of ["..", "../etc", "a..b", "a/b", ".hidden", "a".repeat(65)]) {
		const res = await errorRow(
			{ event_id: "1".repeat(32), release: badRelease, message: "x" },
			"tartan",
			received,
		);
		expect(res?.release).toBe("unknown");
	}
});

test("preserves Rust/JS frame names and applies deterministic scrubText rules", async () => {
	const longIdent = "a_very_long_snake_case_rust_function_identifier_1234";
	const row = await errorRow(
		{
			event_id: "1".repeat(32),
			platform: "rust",
			exception: {
				values: [
					{
						type: "Panic",
						value: "boom",
						stacktrace: {
							frames: [
								{ function: "<tartan::Layer as tower::Service<Req>>::call" },
								{ function: "render::{{closure}}" },
								{ function: "async fetch" },
								{ function: "Object.<anonymous>" },
								{ function: "[native code]" },
								{ function: longIdent },
								{ function: "dead::beef" },
								{ function: "call jane.doe@example.com" },
								{ function: "bad\nline" },
								{ function: "bad\x00nul" },
								{ function: "x".repeat(257) },
							],
						},
					},
				],
			},
		},
		"tartan",
		Date.now(),
	);
	const fns = JSON.parse(row!.frames).map((f: { fn: string }) => f.fn);
	expect(fns).toEqual([
		"<tartan::Layer as tower::Service<Req>>::call",
		"render::{{closure}}",
		"async fetch",
		"Object.<anonymous>",
		"[native code]",
		"[token]",
		"[ip]",
		"call [email]",
		"",
		"",
		"",
	]);
});

test("normalizes native ASLR rel_addr with BigInt and resolves JS debug_meta before templating", async () => {
	const rawJsPath = "/app/build/99999/worker.js";
	const row = await errorRow(
		{
			event_id: "2".repeat(32),
			platform: "rust",
			debug_meta: {
				images: [
					{
						debug_id: "ABCDEF01-2345-6789-ABCD-EF0123456789-1A",
						image_addr: "0x55a000",
						image_size: 1048576,
					},
					{
						debug_id: "0123456789ABCDEF",
						image_addr: "0x7fff000000000000",
						image_size: "0x100000",
					},
					{
						debug_id: "11111111-2222-3333-4444-555555555555",
						code_file: rawJsPath,
					},
				],
			},
			exception: {
				values: [
					{
						type: "Error",
						value: "boom",
						stacktrace: {
							frames: [
								{
									instruction_addr: "0x55c420",
									function: "main",
									vars: { secret: "SECRET" },
								},
								{
									instruction_addr: "0x7fff000000001234",
									function: "high_addr",
								},
								{
									instruction_addr: "0x999999",
									rel_addr: "0xdead",
									function: "out_of_range",
								},
								{
									abs_path: rawJsPath,
									filename: "worker.js",
								},
								{
									filename: "pre.js",
									debug_id: "DEADBEEFDEADBEEF",
								},
								{
									filename: "bad.js",
									debug_id: "../etc/passwd",
								},
							],
						},
					},
				],
			},
		},
		"tartan",
		Date.now(),
	);
	const serialized = JSON.stringify(row);
	expect(serialized).not.toContain("0x55c420");
	expect(serialized).not.toContain("0xdead");
	expect(serialized).not.toContain("SECRET");
	expect(serialized).not.toContain(rawJsPath);
	expect(serialized).not.toContain("etc/passwd");

	const frames = JSON.parse(row!.frames) as Array<Record<string, unknown>>;
	expect(frames[0]).toMatchObject({
		debug_id: "abcdef01-2345-6789-abcd-ef0123456789-1a",
		rel_addr: "0x2420",
	});
	expect(frames[1]).toMatchObject({
		debug_id: "0123456789abcdef",
		rel_addr: "0x1234",
	});
	expect(frames[2]?.rel_addr).toBeUndefined();
	expect(frames[2]?.debug_id).toBeUndefined();
	expect(frames[3]?.debug_id).toBe("11111111-2222-3333-4444-555555555555");
	expect(frames[4]?.debug_id).toBe("deadbeefdeadbeef");
	expect(frames[5]?.debug_id).toBeUndefined();
});

function fullEnv(overrides: Partial<Env> = {}): Env {
	return {
		ERRORS: { send: async () => {} },
		LOGS: { send: async () => {} },
		METRICS: { send: async () => {} },
		SPANS: { send: async () => {} },
		QUOTA: { limit: async () => ({ success: true }) },
		...overrides,
	};
}

test("GET /status validates core and conditional bindings/secrets with no-store", async () => {
	const getStatus = (env: Env, method = "GET") =>
		ingestOtlp(new Request("https://telemetry.rawkode.tools/status", { method }), env);

	const ok = await getStatus(fullEnv());
	expect(ok.status).toBe(200);
	expect(ok.headers.get("content-type")).toBe("application/json");
	expect(ok.headers.get("cache-control")).toBe("no-store");
	expect(await ok.json()).toEqual({ status: "ok" });

	// Empty PUBLIC_PROJECTS and CF_WORKER_PROJECTS do not require extra bindings/secrets.
	expect((await getStatus(fullEnv({ PUBLIC_PROJECTS: [], CF_WORKER_PROJECTS: {} }))).status).toBe(200);

	// Missing any core binding yields degraded 503 with no binding names leaked.
	for (const key of ["ERRORS", "LOGS", "METRICS", "SPANS", "QUOTA"] as const) {
		const res = await getStatus(fullEnv({ [key]: undefined }));
		expect(res.status).toBe(503);
		expect(res.headers.get("cache-control")).toBe("no-store");
		const text = await res.text();
		expect(text).toBe('{"status":"degraded"}');
		expect(text).not.toContain(key);
	}

	// Non-empty PUBLIC_PROJECTS gates public quotas and IP_HASH_SALT.
	const validPublicProject: PublicProject = {
		project: "cuenv-cli",
		sentry_project_id: "2",
		keys: [{ id: "cuenv-1", value: "a".repeat(32), active: true }],
		signals: ["traces"],
		allow_browser: false,
		origins: [],
	};
	const pubEnv = {
		PUBLIC_PROJECTS: [validPublicProject],
		PUBLIC_IP_QUOTA: { limit: async () => ({ success: true }) },
		PUBLIC_IP_GLOBAL_QUOTA: { limit: async () => ({ success: true }) },
		PUBLIC_PROJECT_QUOTA: { limit: async () => ({ success: true }) },
		IP_HASH_SALT: "salt-value",
	};
	expect((await getStatus(fullEnv(pubEnv))).status).toBe(200);
	// Invalid PUBLIC_PROJECTS shapes (overlapping project, reserved :id="1", bad key, wildcard origin).
	for (const badProject of [
		{ ...validPublicProject, project: "tartan" },
		{ ...validPublicProject, sentry_project_id: "1" },
		{ ...validPublicProject, keys: [{ id: "bad", value: "UPPER_NOT_ALLOWED", active: true }] },
		{ ...validPublicProject, allow_browser: true, origins: ["https://*.example.com"] },
		{ ...validPublicProject, allow_browser: true, origins: ["http://app.example.com"] },
	]) {
		const res = await getStatus(
			fullEnv({
				...pubEnv,
				OTLP_ISSUERS: [{ issuer: "https://forge.test", project: "tartan", subjects: ["s"] }],
				PUBLIC_PROJECTS: [badProject],
			}),
		);
		expect(res.status).toBe(503);
	}
	for (const missing of [
		{ PUBLIC_IP_QUOTA: undefined },
		{ PUBLIC_IP_GLOBAL_QUOTA: undefined },
		{ PUBLIC_PROJECT_QUOTA: undefined },
		{ IP_HASH_SALT: undefined },
		{ IP_HASH_SALT: "   " },
	]) {
		const res = await getStatus(fullEnv({ ...pubEnv, ...missing }));
		expect(res.status).toBe(503);
		expect(await res.json()).toEqual({ status: "degraded" });
	}

	// Non-empty CF_WORKER_PROJECTS gates valid CF_OTLP_TOKENS JSON array.
	expect(
		(await getStatus(fullEnv({ CF_WORKER_PROJECTS: { "star-catcher": "star-catcher" }, CF_OTLP_TOKENS: '["tok1","tok2"]' }))).status,
	).toBe(200);
	for (const badTokens of [undefined, "not-json", "{}", "[]", '[""]', "[123]"]) {
		const res = await getStatus(
			fullEnv({ CF_WORKER_PROJECTS: { "star-catcher": "star-catcher" }, CF_OTLP_TOKENS: badTokens }),
		);
		expect(res.status).toBe(503);
		expect(await res.json()).toEqual({ status: "degraded" });
	}

	// Non-GET methods return 405.
	for (const method of ["POST", "PUT", "DELETE"]) {
		expect((await getStatus(fullEnv(), method)).status).toBe(405);
	}
});

test("diagnostic logs are structured JSON, zero-PII, and force project unknown on 401/403", async () => {
	const infoLines: string[] = [];
	const errorLines: string[] = [];
	const infoSpy = spyOn(console, "info").mockImplementation((msg) => {
		infoLines.push(String(msg));
	});
	const errorSpy = spyOn(console, "error").mockImplementation((msg) => {
		errorLines.push(String(msg));
	});
	try {
		await ingest(
			new Request("https://telemetry.invalid/api/1/envelope/", {
				method: "POST",
				headers: { cookie: "sid=SUPERSECRETCOOKIE" },
				body: "jane.doe@example.com 203.0.113.77",
			}),
			fullEnv(),
			"Untrusted Caller!",
		);
		await ingestOtlp(
			new Request("https://telemetry.rawkode.tools/v1/traces", {
				method: "POST",
				headers: {
					authorization: "Bearer SUPERSECRETTOKEN",
					cookie: "sid=SUPERSECRETCOOKIE",
					"content-type": "application/json",
				},
				body: JSON.stringify({ resourceSpans: [{ resource: { attributes: [{ key: "service.name", value: { stringValue: "evil-service" } }] } }] }),
			}),
			fullEnv(),
		);
		await ingestOtlp(new Request("https://telemetry.rawkode.tools/status"), fullEnv({ ERRORS: undefined }));
	} finally {
		infoSpy.mockRestore();
		errorSpy.mockRestore();
	}

	const parsedInfo = infoLines.map((line) => JSON.parse(line) as DiagnosticLog);
	const parsedError = errorLines.map((line) => JSON.parse(line) as DiagnosticLog);
	expect(parsedInfo).toHaveLength(2);
	expect(parsedError).toHaveLength(1);

	for (const entry of [...parsedInfo, ...parsedError]) {
		expect(Object.keys(entry).sort()).toEqual([
			"dropped", "duration_ms", "project", "reason", "rows", "signal", "status", "surface",
		]);
	}
	expect(parsedInfo[0]).toMatchObject({ surface: "binding", signal: "envelope", project: "unknown", status: 403 });
	expect(parsedInfo[1]).toMatchObject({ surface: "public", signal: "traces", project: "unknown", status: 401 });
	expect(parsedError[0]).toMatchObject({ surface: "public", signal: "status", project: "unknown", status: 503, reason: "degraded" });

	const allLogs = [...infoLines, ...errorLines].join("\n");
	for (const forbidden of [
		"SUPERSECRETTOKEN",
		"SUPERSECRETCOOKIE",
		"jane.doe@example.com",
		"203.0.113.77",
		"Untrusted Caller!",
		"evil-service",
		"ERRORS",
	]) {
		expect(allLogs).not.toContain(forbidden);
	}
});

test("hostile non-primitive request.method does not throw or trigger 503", async () => {
	const hostileNull = Object.create(null) as Record<string, unknown>;
	hostileNull.a = 1;
	for (const badMethod of [{ toString: 1, valueOf: 2 }, hostileNull, 123, ["GET"]]) {
		const row = await errorRow(
			{
				event_id: "1".repeat(32),
				message: "hi",
				request: { method: badMethod, url: "https://example.com/a/123" },
			},
			"tartan",
			Date.now(),
		);
		expect(row).not.toBeNull();
		expect(row?.method).toBe("");

		const { rows, post } = setup();
		const res = await post(
			envelope([
				[
					{ type: "event" },
					{
						event_id: "1".repeat(32),
						message: "hi",
						request: { method: badMethod },
					},
				],
			]),
		);
		expect(res.status).toBe(202);
		expect(rows.errors[0]?.value.method).toBe("");
	}
});

test("logRow preserves @ and 40-hex releases from raw attributes before scrubbing", async () => {
	const sha40 = "0123456789abcdef0123456789abcdef01234567";
	const atRelease = await logRow(
		{
			body: "hello",
			attributes: {
				release: { value: "cuenv@0.94.0+deadbeef", type: "string" },
				environment: { value: "staging", type: "string" },
				repository: { value: "cuenv/cuenv", type: "string" },
			},
		},
		"cuenv-cli",
		Date.now(),
	);
	expect(atRelease).toMatchObject({
		release: "cuenv@0.94.0+deadbeef",
		environment: "staging",
		attributes: json({ repository: "cuenv/cuenv" }),
	});
	const shaRelease = await logRow(
		{
			body: "hello",
			attributes: {
				release: sha40,
				environment: "production",
			},
		},
		"tartan",
		Date.now(),
	);
	expect(shaRelease).toMatchObject({
		release: sha40,
		environment: "production",
		attributes: "{}",
	});
});

test("GET /status rejects malformed env shapes, >2 CF tokens, and HEAD", async () => {
	const getStatus = (env: Env, method = "GET") =>
		ingestOtlp(new Request("https://telemetry.rawkode.tools/status", { method }), env);

	for (const badPublic of ["[]", null, {}]) {
		const res = await getStatus(fullEnv({ PUBLIC_PROJECTS: badPublic as unknown as readonly PublicProject[] }));
		expect(res.status).toBe(503);
		expect(res.headers.get("cache-control")).toBe("no-store");
		expect(await res.json()).toEqual({ status: "degraded" });
	}
	for (const badCf of ["{}", null, []]) {
		const res = await getStatus(fullEnv({ CF_WORKER_PROJECTS: badCf as unknown as Readonly<Record<string, string>> }));
		expect(res.status).toBe(503);
		expect(res.headers.get("cache-control")).toBe("no-store");
		expect(await res.json()).toEqual({ status: "degraded" });
	}
	const tooManyTokens = await getStatus(
		fullEnv({
			CF_WORKER_PROJECTS: { "star-catcher": "star-catcher" },
			CF_OTLP_TOKENS: '["tok1","tok2","tok3"]',
		}),
	);
	expect(tooManyTokens.status).toBe(503);
	expect(await tooManyTokens.json()).toEqual({ status: "degraded" });

	const headRes = await getStatus(fullEnv(), "HEAD");
	expect(headRes.status).toBe(405);
	expect(headRes.headers.get("cache-control")).toBe("no-store");
});

test("native ASLR rel_addr enforces half-open intervals, valid sizes/addrs, and 64-bit max", async () => {
	const row = await errorRow(
		{
			event_id: "3".repeat(32),
			platform: "rust",
			debug_meta: {
				images: [
					{ debug_id: "ABCDEF01-2345-6789-ABCD-EF0123456789", image_addr: "0x55a000", image_size: 16 },
					{ debug_id: "1111111111111111", image_addr: "0x700000", image_size: 0 },
					{ debug_id: "2222222222222222", image_addr: "0x700000", image_size: -16 },
					{ debug_id: "3333333333333333", image_addr: "0x700000", image_size: "0x0" },
					{ debug_id: "4444444444444444", image_addr: "0x700000", image_size: 16.5 },
					{ debug_id: "5555555555555555", image_addr: "0x700000", image_size: Number.NaN },
					{ debug_id: "6666666666666666", image_addr: "0x700000", image_size: "123" },
					{ debug_id: "7777777777777777", image_addr: "0x700000", image_size: "0xgg" },
					{ debug_id: "8888888888888888", image_addr: "55a000", image_size: 16 },
					{ debug_id: "9999999999999999", image_addr: "0x", image_size: 16 },
					{ debug_id: "aaaaaaaaaaaaaaaa", image_addr: `0x${"f".repeat(17)}`, image_size: 16 },
					{ debug_id: "bbbbbbbbbbbbbbbb", image_addr: 123, image_size: 16 },
					{ debug_id: "cccccccccccccccc", image_addr: "0xfffffffffffffff0", image_size: 16 },
				],
			},
			exception: {
				values: [
					{
						type: "Panic",
						value: "boom",
						stacktrace: {
							frames: [
								{ instruction_addr: "0x55a000" },
								{ instruction_addr: "0x55a00f" },
								{ instruction_addr: "0x55a010" },
								{ instruction_addr: "0x700004" },
								{ instruction_addr: "0xffffffffffffffff" },
							],
						},
					},
				],
			},
		},
		"tartan",
		Date.now(),
	);
	const frames = JSON.parse(row!.frames) as Array<Record<string, unknown>>;
	expect(frames[0]).toMatchObject({ rel_addr: "0x0", debug_id: "abcdef01-2345-6789-abcd-ef0123456789" });
	expect(frames[1]).toMatchObject({ rel_addr: "0xf", debug_id: "abcdef01-2345-6789-abcd-ef0123456789" });
	expect(frames[2]?.rel_addr).toBeUndefined();
	expect(frames[2]?.debug_id).toBeUndefined();
	expect(frames[3]?.rel_addr).toBeUndefined();
	expect(frames[3]?.debug_id).toBeUndefined();
	expect(frames[4]).toMatchObject({ rel_addr: "0xf", debug_id: "cccccccccccccccc" });

	const exactMax = await errorRow(
		{
			event_id: "4".repeat(32),
			platform: "rust",
			debug_meta: {
				images: [{ debug_id: "dddddddddddddddd", image_addr: "0xffffffffffffffff", image_size: 1 }],
			},
			exception: {
				values: [{ type: "Panic", value: "max", stacktrace: { frames: [{ instruction_addr: "0xffffffffffffffff" }] } }],
			},
		},
		"tartan",
		Date.now(),
	);
	expect(JSON.parse(exactMax!.frames)[0]).toMatchObject({ rel_addr: "0x0", debug_id: "dddddddddddddddd" });
});

async function makeOidcFixtures() {
	const pair = await generateKeyPair("ES256");
	const jwk: JWK = { ...(await exportJWK(pair.publicKey)), kid: "e1", alg: "ES256" };
	const issuer = "https://forge.test";
	const sign = (sub: string) => {
		const now = Math.floor(Date.now() / 1000);
		return new SignJWT({})
			.setProtectedHeader({ alg: "ES256", kid: "e1" })
			.setIssuer(issuer)
			.setSubject(sub)
			.setAudience(audience)
			.setIssuedAt(now)
			.setExpirationTime(now + 600)
			.sign(pair.privateKey);
	};
	const issuers: Issuer[] = [
		{
			issuer,
			project: "tartan",
			subjects: ["tartan-telemetry"],
			signals: ["metrics", "traces"],
			keys: { keys: [jwk] },
		},
		{
			issuer,
			project: "tartan",
			subjects: ["tartan-errors"],
			signals: ["errors"],
			keys: { keys: [jwk] },
		},
	];
	return { issuers, sign };
}

test("Phase 3: OIDC POST /api/1/envelope/ accepts dedicated errors sub, rejects OTLP sub, and handles media/quotas", async () => {
	const { issuers, sign } = await makeOidcFixtures();
	const errors: any[] = [];
	const quotaKeys: string[] = [];
	const env = fullEnv({
		OTLP_ISSUERS: issuers,
		ERRORS: { send: async (batch) => void errors.push(...batch.map((r) => r.value)) },
		QUOTA: {
			limit: async ({ key }) => {
				quotaKeys.push(key);
				return { success: true };
			},
		},
	});
	const errToken = await sign("tartan-errors");
	const otlpToken = await sign("tartan-telemetry");
	const dashedId = "0F9E8D7C-1111-4222-8333-444455556666";
	const expectedId = "0f9e8d7c111142228333444455556666";

	const payload = envelope(
		[
			[{ type: "log" }, { items: [{ timestamp: Date.now() / 1000, level: "info", body: "ignored" }] }],
			[
				{ type: "event" },
				{
					event_id: dashedId,
					timestamp: Date.now() / 1000,
					platform: "rust",
					environment: "staging",
					release: "tartan@1.0.0+abc",
					fingerprint: ["gateway", "upstream-502"],
					contexts: {
						service: { name: "tartan-gateway" },
						response: { status_code: 502 },
						trace: { trace_id: "a".repeat(32), span_id: "b".repeat(16) },
					},
					exception: {
						values: [
							{
								type: "BadGateway",
								value: "upstream 502",
								stacktrace: {
									frames: [{ function: "<tartan::Layer as tower::Service<Req>>::call", in_app: true }],
								},
							},
						],
					},
				},
			],
		],
		{ event_id: dashedId },
	);

	// Gzipped application/x-sentry-envelope with trailing slash.
	const ok = await ingestOtlp(
		new Request("https://telemetry.rawkode.tools/api/1/envelope/", {
			method: "POST",
			headers: {
				authorization: `Bearer ${errToken}`,
				"content-type": "application/x-sentry-envelope; charset=utf-8",
				"content-encoding": "gzip",
			},
			body: Bun.gzipSync(Buffer.from(payload)),
		}),
		env,
	);
	expect(ok.status).toBe(202);
	expect(ok.headers.get("content-type")).toBe("application/json");
	expect(await ok.json()).toEqual({ id: expectedId });
	expect(quotaKeys).toEqual(["oidc-errors:tartan"]);
	expect(errors).toHaveLength(1);
	expect(errors[0]).toMatchObject({
		event_id: expectedId,
		project: "tartan",
		service: "tartan-gateway",
		platform: "rust",
		http_status: "502",
		trace_id: "a".repeat(32),
		span_id: "b".repeat(16),
	});

	// text/plain and absent Content-Type accepted; no trailing slash accepted.
	for (const ct of ["text/plain; charset=utf-8", null]) {
		const headers: Record<string, string> = { authorization: `Bearer ${errToken}` };
		if (ct) headers["content-type"] = ct;
		const res = await ingestOtlp(
			new Request("https://telemetry.rawkode.tools/api/1/envelope", { method: "POST", headers, body: payload }),
			env,
		);
		expect(res.status).toBe(202);
	}

	// Unsupported Content-Type / Content-Encoding -> 415.
	expect(
		(
			await ingestOtlp(
				new Request("https://telemetry.rawkode.tools/api/1/envelope/", {
					method: "POST",
					headers: { authorization: `Bearer ${errToken}`, "content-type": "application/json" },
					body: payload,
				}),
				env,
			)
		).status,
	).toBe(415);
	expect(
		(
			await ingestOtlp(
				new Request("https://telemetry.rawkode.tools/api/1/envelope/", {
					method: "POST",
					headers: { authorization: `Bearer ${errToken}`, "content-encoding": "br" },
					body: payload,
				}),
				env,
			)
		).status,
	).toBe(415);

	// OTLP subject lacking "errors" signal -> 403.
	expect(
		(
			await ingestOtlp(
				new Request("https://telemetry.rawkode.tools/api/1/envelope/", {
					method: "POST",
					headers: { authorization: `Bearer ${otlpToken}`, "content-type": "text/plain" },
					body: payload,
				}),
				env,
			)
		).status,
	).toBe(403);

	// Log-only envelope on HTTP -> logs dropped -> 422.
	const logOnly = envelope([[{ type: "log" }, { items: [{ body: "only log" }] }]]);
	expect(
		(
			await ingestOtlp(
				new Request("https://telemetry.rawkode.tools/api/1/envelope/", {
					method: "POST",
					headers: { authorization: `Bearer ${errToken}` },
					body: logOnly,
				}),
				env,
			)
		).status,
	).toBe(422);

	// Mixing X-Sentry-Auth or ?sentry_key= with Bearer on /api/1/envelope/ -> 401.
	expect(
		(
			await ingestOtlp(
				new Request("https://telemetry.rawkode.tools/api/1/envelope/", {
					method: "POST",
					headers: {
						authorization: `Bearer ${errToken}`,
						"x-sentry-auth": `Sentry sentry_key=${"a".repeat(32)}`,
					},
					body: payload,
				}),
				env,
			)
		).status,
	).toBe(401);

	// Quota hit -> 429 with Retry-After: 60.
	const limited = await ingestOtlp(
		new Request("https://telemetry.rawkode.tools/api/1/envelope/", {
			method: "POST",
			headers: { authorization: `Bearer ${errToken}` },
			body: payload,
		}),
		{ ...env, QUOTA: { limit: async () => ({ success: false }) } },
	);
	expect(limited.status).toBe(429);
	expect(limited.headers.get("retry-after")).toBe("60");
});

test("Phase 3: event_id 3x3 precedence matrix, custom fingerprint validation, and binding log-only unaffected", async () => {
	const idA = "1".repeat(32);
	const idB = "2".repeat(32);
	const dashedA = "11111111-1111-1111-1111-111111111111";
	const enc = (s: string) => new TextEncoder().encode(s);
	const makeEnv = (header: object, ev: object) => enc(envelope([[{ type: "event" }, ev]], header));

	// Both valid and equal (dashed vs hex) -> normalized lowercase 32-hex.
	expect(parse(makeEnv({ event_id: dashedA }, { event_id: idA, message: "ok" })).events[0]!.event_id).toBe(idA);
	// Header only valid, payload absent -> header wins.
	expect(parse(makeEnv({ event_id: idA }, { message: "ok" })).events[0]!.event_id).toBe(idA);
	// Payload only valid, header absent -> payload wins.
	expect(parse(makeEnv({}, { event_id: idB, message: "ok" })).events[0]!.event_id).toBe(idB);
	// Differing valid IDs -> 400.
	expect(() => parse(makeEnv({ event_id: idA }, { event_id: idB, message: "ok" }))).toThrow(Reject);
	// Valid header + malformed payload (and vice versa) -> 400.
	for (const bad of ["not-a-uuid", "", null, "0".repeat(32)]) {
		try {
			parse(makeEnv({ event_id: idA }, { event_id: bad, message: "ok" }));
			throw new Error("expected 400");
		} catch (e) {
			expect((e as Reject).status).toBe(400);
		}
		try {
			parse(makeEnv({ event_id: bad }, { event_id: idA, message: "ok" }));
			throw new Error("expected 400");
		} catch (e) {
			expect((e as Reject).status).toBe(400);
		}
	}
	// Neither valid -> event_id set to "" so errorRow returns null (-> 422).
	const neither = parse(makeEnv({ event_id: "bad" }, { event_id: "0".repeat(32), message: "ok" }));
	expect(neither.events[0]!.event_id).toBe("");
	expect(await errorRow(neither.events[0]!, "tartan", Date.now())).toBeNull();

	// Private Ingest log-only envelope unaffected by absent/malformed header event_id.
	const { post, rows } = setup();
	const logRes = await post(
		envelope([[{ type: "log" }, { items: [{ body: "private log" }] }]], { event_id: "not-a-uuid" }),
	);
	expect(logRes.status).toBe(202);
	expect(rows.logs).toHaveLength(1);

	// Custom fingerprint: valid 1-8 tokens vs empty [], >8, "{{ default }}", and public ignored.
	const now = Date.now();
	const base = { event_id: idA, exception: { values: [{ type: "Err", value: "boom" }] } };
	const derived = await errorRow(base, "tartan", now);
	const emptyFp = await errorRow({ ...base, fingerprint: [] }, "tartan", now);
	const tooManyFp = await errorRow({ ...base, fingerprint: Array(9).fill("a") }, "tartan", now);
	const defaultMix = await errorRow({ ...base, fingerprint: ["{{ default }}", "a"] }, "tartan", now);
	const custom = await errorRow({ ...base, fingerprint: ["gw", "502"] }, "tartan", now);
	const publicIgnored = await errorRow(
		{ ...base, fingerprint: ["gw", "502"] },
		"tartan",
		now,
		{ allowCustomFingerprint: false },
	);
	expect(emptyFp!.fingerprint).toBe(derived!.fingerprint);
	expect(tooManyFp!.fingerprint).toBe(derived!.fingerprint);
	expect(defaultMix!.fingerprint).toBe(derived!.fingerprint);
	expect(custom!.fingerprint).not.toBe(derived!.fingerprint);
	expect(publicIgnored!.fingerprint).toBe(derived!.fingerprint);
});

test("Phase 4: streaming read() enforces compressed/unpacked caps and ignores spoofed content-length", async () => {
	// Spoofed small content-length with body exceeding cap -> 413.
	const over = new Uint8Array(2048).fill(65);
	const spoofed = new Request("https://t.test/", {
		method: "POST",
		headers: { "content-length": "10" },
		body: over,
	});
	try {
		await read(spoofed, 1024, false, 1024);
		throw new Error("expected 413");
	} catch (e) {
		expect((e as Reject).status).toBe(413);
	}

	// Spoofed large content-length -> fast-fail 413.
	try {
		await read(
			new Request("https://t.test/", {
				method: "POST",
				headers: { "content-length": "99999" },
				body: "small",
			}),
			1024,
			false,
			1024,
		);
		throw new Error("expected 413");
	} catch (e) {
		expect((e as Reject).status).toBe(413);
	}

	// Empty gzip body -> 400.
	try {
		await read(new Request("https://t.test/", { method: "POST", body: new Uint8Array(0) }), 1024, true, 1024);
		throw new Error("expected 400");
	} catch (e) {
		expect((e as Reject).status).toBe(400);
	}
});

test("Phase 4: public-key error intake, :id regex, auth grammar, 3 quotas, fail-closed salt/IP, and CORS", async () => {
	const appKey = "a".repeat(32);
	const browserKey = "b".repeat(32);
	const revokedKey = "c".repeat(32);
	const otherKey = "d".repeat(32);
	const allowedOrigin = "https://app.rawkode.academy";
	const publicProjects: PublicProject[] = [
		{
			project: "cuenv-cli",
			sentry_project_id: "2",
			keys: [
				{ id: "active", value: appKey, active: true },
				{ id: "revoked", value: revokedKey, active: false },
			],
			signals: ["errors"],
			allow_browser: false,
			origins: [],
		},
		{
			project: "academy-web",
			sentry_project_id: "3",
			keys: [{ id: "web", value: browserKey, active: true }],
			signals: ["errors", "traces"],
			allow_browser: true,
			origins: [allowedOrigin],
		},
		{
			project: "traces-only",
			sentry_project_id: "10",
			keys: [{ id: "tr", value: otherKey, active: true }],
			signals: ["traces"],
			allow_browser: false,
			origins: [],
		},
	];
	const errors: any[] = [];
	const seenKeys: string[] = [];
	const env = fullEnv({
		PUBLIC_PROJECTS: publicProjects,
		IP_HASH_SALT: "test-salt-value",
		ERRORS: { send: async (batch) => void errors.push(...batch.map((r) => r.value)) },
		PUBLIC_IP_GLOBAL_QUOTA: {
			limit: async ({ key }) => {
				seenKeys.push(key);
				return { success: true };
			},
		},
		PUBLIC_IP_QUOTA: {
			limit: async ({ key }) => {
				seenKeys.push(key);
				return { success: true };
			},
		},
		PUBLIC_PROJECT_QUOTA: {
			limit: async ({ key }) => {
				seenKeys.push(key);
				return { success: true };
			},
		},
	});
	const body = envelope([
		[
			{ type: "event" },
			{
				event_id: "e".repeat(32),
				fingerprint: ["caller", "spoof"],
				exception: {
					values: [
						{
							type: "Error",
							value: "boom",
							stacktrace: { frames: Array.from({ length: 40 }, (_, i) => ({ function: `f${i}` })) },
						},
					],
				},
			},
		],
	]);

	// Non-numeric / leading-zero :id -> 404.
	for (const badPath of ["/api/0/envelope/", "/api/01/envelope/", "/api/02/envelope/", "/api/abc/envelope/"]) {
		expect((await ingestOtlp(new Request(`https://telemetry.rawkode.tools${badPath}`, { method: "POST", body }), env)).status).toBe(404);
	}
	// Reserved :id="1" with public key -> 401; Bearer on :id="2" -> 401.
	expect(
		(
			await ingestOtlp(
				new Request("https://telemetry.rawkode.tools/api/1/envelope/", {
					method: "POST",
					headers: { "x-sentry-auth": `Sentry sentry_key=${appKey}`, "cf-connecting-ip": "198.51.100.9" },
					body,
				}),
				env,
			)
		).status,
	).toBe(401);
	expect(
		(
			await ingestOtlp(
				new Request("https://telemetry.rawkode.tools/api/2/envelope/", {
					method: "POST",
					headers: { authorization: "Bearer some.jwt.token", "cf-connecting-ip": "198.51.100.9" },
					body,
				}),
				env,
			)
		).status,
	).toBe(401);

	// Valid non-browser report on /api/2/envelope/ with X-Sentry-Auth -> 202, 30 frames max, salted quotas, ignored fingerprint.
	const ok = await ingestOtlp(
		new Request("https://telemetry.rawkode.tools/api/2/envelope/", {
			method: "POST",
			headers: {
				"x-sentry-auth": `Sentry sentry_version=7, sentry_key=${appKey}`,
				"cf-connecting-ip": "198.51.100.9",
				"content-type": "text/plain",
			},
			body,
		}),
		env,
	);
	expect(ok.status).toBe(202);
	expect(await ok.json()).toEqual({ id: "e".repeat(32) });
	expect(ok.headers.get("access-control-allow-origin")).toBeNull();
	expect(errors).toHaveLength(1);
	expect(JSON.parse(errors[0].frames)).toHaveLength(30);
	const expectedDerived = await errorRow(
		{
			event_id: "e".repeat(32),
			exception: {
				values: [{ type: "Error", value: "boom", stacktrace: { frames: Array.from({ length: 40 }, (_, i) => ({ function: `f${i}` })) } }],
			},
		},
		"cuenv-cli",
		Date.now(),
		{ maxFrames: 30, allowCustomFingerprint: false },
	);
	expect(errors[0].fingerprint).toBe(expectedDerived!.fingerprint);
	expect(seenKeys.every((k) => !k.includes("198.51.100.9"))).toBe(true);
	expect(seenKeys[0]).toMatch(/^ipg:[0-9a-f]{32}$/);
	expect(seenKeys[1]).toMatch(/^ip:[0-9a-f]{32}:cuenv-cli:errors$/);
	expect(seenKeys[2]).toBe("pub:cuenv-cli:errors");

	// Duplicate/conflicting sentry_key, revoked key -> 401; wrong :id / wrong signal -> 403.
	for (const init of [
		{ url: undefined, headers: { "x-sentry-auth": `Sentry sentry_key=${appKey}, sentry_key=${appKey}`, "cf-connecting-ip": "198.51.100.9" } as Record<string, string> },
		{ url: `/api/2/envelope/?sentry_key=${browserKey}`, headers: { "x-sentry-auth": `Sentry sentry_key=${appKey}`, "cf-connecting-ip": "198.51.100.9" } as Record<string, string> },
		{ url: `/api/2/envelope/?sentry_key=${appKey}&sentry_key=${appKey}`, headers: { "cf-connecting-ip": "198.51.100.9" } as Record<string, string> },
		{ url: undefined, headers: { "x-sentry-auth": `Sentry sentry_key=${revokedKey}`, "cf-connecting-ip": "198.51.100.9" } as Record<string, string> },
	]) {
		expect(
			(
				await ingestOtlp(
					new Request(`https://telemetry.rawkode.tools${init.url ?? "/api/2/envelope/"}`, {
						method: "POST",
						headers: init.headers,
						body,
					}),
					env,
				)
			).status,
		).toBe(401);
	}
	expect(
		(
			await ingestOtlp(
				new Request("https://telemetry.rawkode.tools/api/2/envelope/", {
					method: "POST",
					headers: { "x-sentry-auth": `Sentry sentry_key=${browserKey}`, "cf-connecting-ip": "198.51.100.9" },
					body,
				}),
				env,
			)
		).status,
	).toBe(403);
	expect(
		(
			await ingestOtlp(
				new Request("https://telemetry.rawkode.tools/api/10/envelope/", {
					method: "POST",
					headers: { "x-sentry-auth": `Sentry sentry_key=${otherKey}`, "cf-connecting-ip": "198.51.100.9" },
					body,
				}),
				env,
			)
		).status,
	).toBe(403);

	// Fail-closed IP_HASH_SALT (503) and cf-connecting-ip (403).
	expect(
		(
			await ingestOtlp(
				new Request("https://telemetry.rawkode.tools/api/2/envelope/", {
					method: "POST",
					headers: { "x-sentry-auth": `Sentry sentry_key=${appKey}`, "cf-connecting-ip": "198.51.100.9" },
					body,
				}),
				{ ...env, IP_HASH_SALT: undefined },
			)
		).status,
	).toBe(503);
	expect(
		(
			await ingestOtlp(
				new Request("https://telemetry.rawkode.tools/api/2/envelope/", {
					method: "POST",
					headers: { "x-sentry-auth": `Sentry sentry_key=${appKey}` },
					body,
				}),
				env,
			)
		).status,
	).toBe(403);

	// Origin on non-browser key -> 403.
	expect(
		(
			await ingestOtlp(
				new Request("https://telemetry.rawkode.tools/api/2/envelope/", {
					method: "POST",
					headers: {
						"x-sentry-auth": `Sentry sentry_key=${appKey}`,
						"cf-connecting-ip": "198.51.100.9",
						origin: allowedOrigin,
					},
					body,
				}),
				env,
			)
		).status,
	).toBe(403);

	// Unauthenticated OPTIONS preflight (204 with exact CORS headers vs 403).
	const preflightOk = await ingestOtlp(
		new Request("https://telemetry.rawkode.tools/api/3/envelope/", {
			method: "OPTIONS",
			headers: { origin: allowedOrigin },
		}),
		env,
	);
	expect(preflightOk.status).toBe(204);
	expect(preflightOk.headers.get("access-control-allow-origin")).toBe(allowedOrigin);
	expect(preflightOk.headers.get("vary")).toBe("Origin");
	expect(preflightOk.headers.get("access-control-allow-methods")).toBe("POST, OPTIONS");
	expect(preflightOk.headers.get("access-control-allow-headers")).toBe(
		"Content-Type, Content-Encoding, X-Telemetry-Key, X-Sentry-Auth",
	);
	expect(preflightOk.headers.get("access-control-max-age")).toBe("600");
	expect(
		(
			await ingestOtlp(
				new Request("https://telemetry.rawkode.tools/api/3/envelope/", {
					method: "OPTIONS",
					headers: { origin: "https://evil.example" },
				}),
				env,
			)
		).status,
	).toBe(403);

	// Browser POST echoes exact ACAO + Vary on both 202 and 4xx.
	const browserPost = await ingestOtlp(
		new Request("https://telemetry.rawkode.tools/api/3/envelope/", {
			method: "POST",
			headers: {
				"x-sentry-auth": `Sentry sentry_key=${browserKey}`,
				"cf-connecting-ip": "198.51.100.9",
				origin: allowedOrigin,
			},
			body,
		}),
		env,
	);
	expect(browserPost.status).toBe(202);
	expect(browserPost.headers.get("access-control-allow-origin")).toBe(allowedOrigin);
	expect(browserPost.headers.get("vary")).toBe("Origin");
	const browserBad = await ingestOtlp(
		new Request("https://telemetry.rawkode.tools/api/3/envelope/", {
			method: "POST",
			headers: {
				"x-sentry-auth": `Sentry sentry_key=${browserKey}`,
				"cf-connecting-ip": "198.51.100.9",
				origin: allowedOrigin,
			},
			body: "x".repeat(65 * 1024),
		}),
		env,
	);
	expect(browserBad.status).toBe(413);
	expect(browserBad.headers.get("access-control-allow-origin")).toBe(allowedOrigin);
	expect(browserBad.headers.get("vary")).toBe("Origin");

	// Each of the 3 public quotas enforces 429 + Retry-After: 60.
	for (const quotaBinding of ["PUBLIC_IP_GLOBAL_QUOTA", "PUBLIC_IP_QUOTA", "PUBLIC_PROJECT_QUOTA"] as const) {
		const res = await ingestOtlp(
			new Request("https://telemetry.rawkode.tools/api/2/envelope/", {
				method: "POST",
				headers: { "x-sentry-auth": `Sentry sentry_key=${appKey}`, "cf-connecting-ip": "198.51.100.9" },
				body,
			}),
			{ ...env, [quotaBinding]: { limit: async () => ({ success: false }) } },
		);
		expect(res.status).toBe(429);
		expect(res.headers.get("retry-after")).toBe("60");
	}
	// Max 5 dropped items on public error envelopes.
	const sixDropped = envelope(Array.from({ length: 6 }, () => [{ type: "session" }, {}]));
	expect(
		(
			await ingestOtlp(
				new Request("https://telemetry.rawkode.tools/api/2/envelope/", {
					method: "POST",
					headers: { "x-sentry-auth": `Sentry sentry_key=${appKey}`, "cf-connecting-ip": "198.51.100.9" },
					body: sixDropped,
				}),
				env,
			)
		).status,
	).toBe(413);
});

test("Task 7.1: public-key rotation, revocation, CF_WORKER_PROJECTS non-overlap, envelope media types, and browser 401 CORS", async () => {
	const oldKey = "1".repeat(32);
	const newKey = "2".repeat(32);
	const webKey = "3".repeat(32);
	const webOrigin = "https://docs.rawkode.academy";
	const body = envelope([
		[{ type: "event" }, { event_id: "f".repeat(32), message: "rotation check" }],
	]);
	const makePublicEnv = (oldActive: boolean) =>
		fullEnv({
			PUBLIC_PROJECTS: [
				{
					project: "desktop-app",
					sentry_project_id: "2",
					keys: [
						{ id: "k-old", value: oldKey, active: oldActive },
						{ id: "k-new", value: newKey, active: true },
					],
					signals: ["errors"],
					allow_browser: false,
					origins: [],
				},
				{
					project: "docs-web",
					sentry_project_id: "3",
					keys: [{ id: "k-web", value: webKey, active: true }],
					signals: ["errors"],
					allow_browser: true,
					origins: [webOrigin],
				},
			],
			IP_HASH_SALT: "rotation-salt",
			PUBLIC_IP_QUOTA: { limit: async () => ({ success: true }) },
			PUBLIC_IP_GLOBAL_QUOTA: { limit: async () => ({ success: true }) },
			PUBLIC_PROJECT_QUOTA: { limit: async () => ({ success: true }) },
		});

	// Both active keys work during rotation overlap.
	const activeEnv = makePublicEnv(true);
	for (const key of [oldKey, newKey]) {
		const res = await ingestOtlp(
			new Request("https://telemetry.rawkode.tools/api/2/envelope/", {
				method: "POST",
				headers: {
					"x-sentry-auth": `Sentry sentry_key=${key}`,
					"cf-connecting-ip": "198.51.100.12",
				},
				body,
			}),
			activeEnv,
		);
		expect(res.status).toBe(202);
	}

	// Revoking k-old cuts it off immediately while k-new stays accepted.
	const rotatedEnv = makePublicEnv(false);
	expect(
		(
			await ingestOtlp(
				new Request("https://telemetry.rawkode.tools/api/2/envelope/", {
					method: "POST",
					headers: {
						"x-sentry-auth": `Sentry sentry_key=${oldKey}`,
						"cf-connecting-ip": "198.51.100.12",
					},
					body,
				}),
				rotatedEnv,
			)
		).status,
	).toBe(401);
	expect(
		(
			await ingestOtlp(
				new Request("https://telemetry.rawkode.tools/api/2/envelope/", {
					method: "POST",
					headers: {
						"x-sentry-auth": `Sentry sentry_key=${newKey}`,
						"cf-connecting-ip": "198.51.100.12",
					},
					body,
				}),
				rotatedEnv,
			)
		).status,
	).toBe(202);

	// Non-overlapping project labels against CF_WORKER_PROJECTS fail closed with 503.
	const colliding: PublicProject[] = [
		{
			project: "star-catcher",
			sentry_project_id: "2",
			keys: [{ id: "k", value: oldKey, active: true }],
			signals: ["errors", "traces"],
			allow_browser: false,
			origins: [],
		},
	];
	expect(validatePublicProjects(colliding, [], { "star-catcher": "star-catcher" })).toBeNull();
	const collideEnv = fullEnv({
		PUBLIC_PROJECTS: colliding,
		CF_WORKER_PROJECTS: { "star-catcher": "star-catcher" },
		IP_HASH_SALT: "salt",
		PUBLIC_IP_QUOTA: { limit: async () => ({ success: true }) },
		PUBLIC_IP_GLOBAL_QUOTA: { limit: async () => ({ success: true }) },
		PUBLIC_PROJECT_QUOTA: { limit: async () => ({ success: true }) },
	});
	expect(
		(
			await ingestOtlp(
				new Request("https://telemetry.rawkode.tools/api/2/envelope/", {
					method: "POST",
					headers: {
						"x-sentry-auth": `Sentry sentry_key=${oldKey}`,
						"cf-connecting-ip": "198.51.100.12",
					},
					body,
				}),
				collideEnv,
			)
		).status,
	).toBe(503);
	expect(
		(
			await ingestOtlp(
				new Request("https://telemetry.rawkode.tools/v1/traces", {
					method: "POST",
					headers: {
						"x-telemetry-key": oldKey,
						"cf-connecting-ip": "198.51.100.12",
						"content-type": "application/json",
					},
					body: "{}",
				}),
				collideEnv,
			)
		).status,
	).toBe(503);

	// Public-key envelope media types & encodings.
	for (const req of [
		new Request("https://telemetry.rawkode.tools/api/2/envelope/", {
			method: "POST",
			headers: {
				"x-sentry-auth": `Sentry sentry_key=${newKey}`,
				"cf-connecting-ip": "198.51.100.12",
				"content-type": "application/x-sentry-envelope",
			},
			body,
		}),
		new Request("https://telemetry.rawkode.tools/api/2/envelope/", {
			method: "POST",
			headers: {
				"x-sentry-auth": `Sentry sentry_key=${newKey}`,
				"cf-connecting-ip": "198.51.100.12",
				"content-type": "application/x-sentry-envelope; charset=utf-8",
				"content-encoding": "gzip",
			},
			body: Bun.gzipSync(Buffer.from(body)),
		}),
		new Request("https://telemetry.rawkode.tools/api/2/envelope/", {
			method: "POST",
			headers: {
				"x-sentry-auth": `Sentry sentry_key=${newKey}`,
				"cf-connecting-ip": "198.51.100.12",
				"content-type": "text/plain",
			},
			body,
		}),
		new Request("https://telemetry.rawkode.tools/api/2/envelope/", {
			method: "POST",
			headers: {
				"x-sentry-auth": `Sentry sentry_key=${newKey}`,
				"cf-connecting-ip": "198.51.100.12",
			},
			body,
		}),
	]) {
		expect((await ingestOtlp(req, rotatedEnv)).status).toBe(202);
	}
	for (const badHeaders of [
		{ "content-type": "application/json" },
		{ "content-type": "application/x-sentry-envelope", "content-encoding": "br" },
	] as Array<Record<string, string>>) {
		expect(
			(
				await ingestOtlp(
					new Request("https://telemetry.rawkode.tools/api/2/envelope/", {
						method: "POST",
						headers: {
							"x-sentry-auth": `Sentry sentry_key=${newKey}`,
							"cf-connecting-ip": "198.51.100.12",
							...badHeaders,
						},
						body,
					}),
					rotatedEnv,
				)
			).status,
		).toBe(415);
	}

	// Mixing Authorization: Bearer with ?sentry_key= on /api/1/envelope/ -> 401.
	expect(
		(
			await ingestOtlp(
				new Request(`https://telemetry.rawkode.tools/api/1/envelope/?sentry_key=${newKey}`, {
					method: "POST",
					headers: { authorization: "Bearer fake.jwt.token" },
					body,
				}),
				rotatedEnv,
			)
		).status,
	).toBe(401);

	// Browser POST /api/3/envelope/ returning 401 still echoes exact ACAO + Vary: Origin.
	const browser401 = await ingestOtlp(
		new Request("https://telemetry.rawkode.tools/api/3/envelope/", {
			method: "POST",
			headers: { origin: webOrigin, "cf-connecting-ip": "198.51.100.12" },
			body,
		}),
		rotatedEnv,
	);
	expect(browser401.status).toBe(401);
	expect(browser401.headers.get("access-control-allow-origin")).toBe(webOrigin);
	expect(browser401.headers.get("vary")).toBe("Origin");
});

test("Task 7.1: diagnostic logs force project unknown and omit keys/tokens/IPs on public-key and cf-otlp 401/403", async () => {
	const revokedKey = "9".repeat(32);
	const rawIp = "203.0.113.88";
	const cfToken = "cf-secret-token-should-not-log";
	const env = fullEnv({
		PUBLIC_PROJECTS: [
			{
				project: "pub-cli",
				sentry_project_id: "2",
				keys: [{ id: "rev", value: revokedKey, active: false }],
				signals: ["errors"],
				allow_browser: false,
				origins: [],
			},
			{
				project: "pub-active",
				sentry_project_id: "3",
				keys: [{ id: "act", value: "8".repeat(32), active: true }],
				signals: ["errors"],
				allow_browser: false,
				origins: [],
			},
		],
		IP_HASH_SALT: "diag-salt",
		PUBLIC_IP_QUOTA: { limit: async () => ({ success: true }) },
		PUBLIC_IP_GLOBAL_QUOTA: { limit: async () => ({ success: true }) },
		PUBLIC_PROJECT_QUOTA: { limit: async () => ({ success: true }) },
		CF_WORKER_PROJECTS: { "star-catcher": "star-catcher" },
		CF_OTLP_TOKENS: JSON.stringify([cfToken]),
	});
	const lines: string[] = [];
	const infoSpy = spyOn(console, "info").mockImplementation((msg) => void lines.push(String(msg)));
	try {
		// Public revoked key -> 401.
		expect(
			(
				await ingestOtlp(
					new Request("https://telemetry.rawkode.tools/api/2/envelope/", {
						method: "POST",
						headers: { "x-sentry-auth": `Sentry sentry_key=${revokedKey}`, "cf-connecting-ip": rawIp },
						body: "{}",
					}),
					env,
				)
			).status,
		).toBe(401);
		// Public wrong :id -> 403.
		expect(
			(
				await ingestOtlp(
					new Request("https://telemetry.rawkode.tools/api/2/envelope/", {
						method: "POST",
						headers: { "x-sentry-auth": `Sentry sentry_key=${"8".repeat(32)}`, "cf-connecting-ip": rawIp },
						body: "{}",
					}),
					env,
				)
			).status,
		).toBe(403);
		// Public missing IP -> 403.
		expect(
			(
				await ingestOtlp(
					new Request("https://telemetry.rawkode.tools/api/3/envelope/", {
						method: "POST",
						headers: { "x-sentry-auth": `Sentry sentry_key=${"8".repeat(32)}` },
						body: "{}",
					}),
					env,
				)
			).status,
		).toBe(403);
		// Public disallowed Origin -> 403.
		expect(
			(
				await ingestOtlp(
					new Request("https://telemetry.rawkode.tools/api/3/envelope/", {
						method: "POST",
						headers: {
							"x-sentry-auth": `Sentry sentry_key=${"8".repeat(32)}`,
							"cf-connecting-ip": rawIp,
							origin: "https://evil.example",
						},
						body: "{}",
					}),
					env,
				)
			).status,
		).toBe(403);
		// cf-otlp bad token -> 401.
		expect(
			(
				await ingestOtlp(
					new Request("https://telemetry.rawkode.tools/v1/traces", {
						method: "POST",
						headers: { "x-cf-telemetry-token": "wrong-cf-token", "content-type": "application/json" },
						body: '{"resourceSpans":[]}',
					}),
					env,
				)
			).status,
		).toBe(401);
		// cf-otlp all-unlisted -> 200 {} with project: "unknown" and reason: "unlisted_worker".
		const unlistedRes = await ingestOtlp(
			new Request("https://telemetry.rawkode.tools/v1/traces", {
				method: "POST",
				headers: { "x-cf-telemetry-token": cfToken, "content-type": "application/json" },
				body: JSON.stringify({
					resourceSpans: [
						{ resource: { attributes: [{ key: "service.name", value: { stringValue: "evil-worker" } }] }, scopeSpans: [] },
					],
				}),
			}),
			env,
		);
		expect(unlistedRes.status).toBe(200);
		expect(unlistedRes.headers.get("content-type")).toBe("application/json");
		expect(await unlistedRes.json()).toEqual({});
	} finally {
		infoSpy.mockRestore();
	}

	const entries = lines.map((line) => JSON.parse(line) as DiagnosticLog);
	expect(entries).toHaveLength(6);
	for (const entry of entries.slice(0, 5)) {
		expect([401, 403]).toContain(entry.status);
		expect(entry.project).toBe("unknown");
	}
	expect(entries[5]).toMatchObject({
		status: 200,
		reason: "unlisted_worker",
		project: "unknown",
		rows: 0,
	});
	const joined = lines.join("\n");
	for (const forbidden of [
		revokedKey,
		"8".repeat(32),
		rawIp,
		cfToken,
		"wrong-cf-token",
		"evil-worker",
		"pub-cli",
		"pub-active",
	]) {
		expect(joined).not.toContain(forbidden);
	}
});
