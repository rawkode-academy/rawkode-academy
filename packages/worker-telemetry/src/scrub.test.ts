import { expect, test } from "bun:test";
import * as Sentry from "@sentry/cloudflare";
import type { ErrorEvent, Log } from "@sentry/cloudflare";
import { buildTelemetryOptions, scrubEvent, scrubLog } from "./index";
import { normalizeDebugId, safeAttributes, scrubText, templatePath } from "./scrub";

// Seeded fake personal data. None of it may survive any scrubber.
export const seeded = [
	"jane.doe@example.com",
	"203.0.113.77",
	"2001:db8:85a3:0:0:8a2e:370:7334",
	"eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c",
	"ghp_abcdefghijklmnopqrstuvwxyz0123456789",
	"sk_live_abcdefghijklmnop",
	"AKIAABCDEFGHIJKLMNOP",
	"hunter2hunter2",
	"0123456789abcdef0123456789abcdef01234567",
];

test("removes every seeded secret from free text", () => {
	const text = `fail for ${seeded[0]} from ${seeded[1]} and ${seeded[2]} jwt=${seeded[3]} gh ${seeded[4]} ${seeded[5]} ${seeded[6]} password=${seeded[7]} sha ${seeded[8]}`;
	const out = scrubText(text);
	for (const secret of seeded) expect(out).not.toContain(secret);
	expect(out).toContain("[email]");
});

test("strips URL queries and sensitive key/value pairs", () => {
	const out = scrubText(
		"GET https://api.example.com/v1/users?email=a@b.co&token=abc failed; cookie: sid=abc123; api_key=xyz",
	);
	expect(out).not.toMatch(/a@b\.co|token=abc|sid=abc123|xyz/);
	expect(out).toContain("https://api.example.com/v1/users?[query]");
});

test("leaves ordinary messages alone", () => {
	expect(scrubText("Failed to fetch stars for cuenv/cuenv: 502")).toBe(
		"Failed to fetch stars for cuenv/cuenv: 502",
	);
	expect(scrubText("took 12:34:56 to run")).toBe("took 12:34:56 to run");
});

test("truncates", () => {
	expect(scrubText("a ".repeat(2000), 100).length).toBe(100);
});

test("path templates carry no ids, host or query", () => {
	expect(
		templatePath("https://rawkode.link/go/12345/9f1c2b3a-0000-4000-8000-000000000000?x=jane@example.com"),
	).toBe("/go/:id/:id");
	expect(templatePath("/u/jane@example.com/profile")).toBe("/u/:id/profile");
	expect(templatePath("/videos/abcdefghijklmnopqrstuvwxyz")).toBe("/videos/:id");
	expect(templatePath("/videos/intro-to-cilium")).toBe("/videos/intro-to-cilium");
});

test("attributes drop sensitive keys and scrub values", () => {
	const out = safeAttributes({
		repository: { value: "cuenv/cuenv", type: "string" },
		user_email: "jane@example.com",
		authToken: "abc",
		"sentry.sdk.name": "x",
		note: "mail jane@example.com",
		count: 3,
		nested: { a: 1 },
	});
	expect(out).toEqual({ repository: "cuenv/cuenv", note: "mail [email]", count: 3 });
});

test("normalizeDebugId validates lowercase non-zero UUID and hex IDs", () => {
	expect(normalizeDebugId("0F9E8D7C-1111-4222-8333-444455556666")).toBe(
		"0f9e8d7c-1111-4222-8333-444455556666",
	);
	expect(normalizeDebugId("0F9E8D7C-1111-4222-8333-444455556666-1A")).toBe(
		"0f9e8d7c-1111-4222-8333-444455556666-1a",
	);
	expect(normalizeDebugId("0123456789ABCDEF")).toBe("0123456789abcdef");
	expect(normalizeDebugId("A".repeat(64))).toBe("a".repeat(64));

	for (const bad of [
		undefined,
		null,
		123,
		"",
		"00000000-0000-0000-0000-000000000000",
		"00000000-0000-0000-0000-000000000000-1",
		"0".repeat(32),
		"----------------",
		"../etc/passwd",
		"a".repeat(15),
		"a".repeat(65),
		" 0f9e8d7c-1111-4222-8333-444455556666",
		"0f9e8d7c-1111-4222-8333-444455556666\n",
	]) {
		expect(normalizeDebugId(bad)).toBeUndefined();
	}
});

test("scrubEvent attaches validated debug_id before templating and deletes debug_meta", () => {
	const rawCodeFile = "/build/secret-dir/users/12345/bundle.js";
	const rawFilenameFile = "/build/other/99999/worker.js";
	const event = {
		event_id: "a".repeat(32),
		debug_meta: {
			images: [
				{
					type: "sourcemap",
					code_file: rawCodeFile,
					debug_id: "0F9E8D7C-1111-4222-8333-444455556666",
				},
				{
					type: "sourcemap",
					code_file: rawFilenameFile,
					debug_id: "ABCDEF0123456789",
				},
				{
					type: "sourcemap",
					code_file: "/build/invalid.js",
					debug_id: "../traversal",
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
								abs_path: rawCodeFile,
								filename: "bundle.js",
								lineno: 10,
								colno: 2,
								vars: { secret: "nope" },
							},
							{
								filename: rawFilenameFile,
								lineno: 20,
								colno: 3,
							},
							{
								filename: "preattached.js",
								debug_id: "11111111-2222-3333-4444-555555555555",
							} as Record<string, unknown>,
							{
								abs_path: "/build/invalid.js",
								debug_id: "00000000-0000-0000-0000-000000000000",
							} as Record<string, unknown>,
						],
					},
				},
			],
		},
	} as unknown as ErrorEvent;

	const scrubbed = scrubEvent(event);
	expect("debug_meta" in scrubbed).toBe(false);
	const serialized = JSON.stringify(scrubbed);
	expect(serialized).not.toContain(rawCodeFile);
	expect(serialized).not.toContain(rawFilenameFile);
	expect(serialized).not.toContain("secret-dir");
	expect(serialized).not.toContain("traversal");
	expect(serialized).not.toContain("nope");

	const frames = scrubbed.exception?.values?.[0]?.stacktrace?.frames as Array<
		Record<string, unknown>
	>;
	expect(frames[0]?.debug_id).toBe("0f9e8d7c-1111-4222-8333-444455556666");
	expect(frames[0]?.abs_path).toBeUndefined();
	expect(frames[1]?.filename).toBe("/build/other/:id/worker.js");
	expect(frames[1]?.debug_id).toBe("abcdef0123456789");
	expect(frames[2]?.debug_id).toBe("11111111-2222-3333-4444-555555555555");
	expect("debug_id" in frames[3]!).toBe(false);
});

test("scrubText redacts secrets immediately following non-sensitive word: or word= prefixes", () => {
	const cases: Array<[string, string, string]> = [
		["TypeError: password=hunter2hunter2", "TypeError: password=[redacted]", "hunter2hunter2"],
		["Error: token=mysecret123", "Error: token=[redacted]", "mysecret123"],
		["failed: api_key=xyz987654", "failed: api_key=[redacted]", "xyz987654"],
		["reason: session_id=s3cr3tval", "reason: session_id=[redacted]", "s3cr3tval"],
		["prefix:secret=topsecret", "prefix:secret=[redacted]", "topsecret"],
		["foo=bar:password=hunter2hunter2", "foo=bar:password=[redacted]", "hunter2hunter2"],
		['Error: "password=hunter2hunter2"', 'Error: "password=[redacted]', "hunter2hunter2"],
		["msg: 'token=mysecret123'", "msg: 'token=[redacted]", "mysecret123"],
		["err: auth_token: abcdef12345", "err: auth_token=[redacted]", "abcdef12345"],
		['AuthError: api_key="sk_custom_12345"', "AuthError: api_key=[redacted]", "sk_custom_12345"],
	];
	for (const [input, expected, secret] of cases) {
		const out = scrubText(input);
		expect(out).toBe(expected);
		expect(out).not.toContain(secret);
		expect(scrubText(out)).toBe(expected);
	}
});

test("safeAttributes drops forbidden prototype-pollution keys", () => {
	const input = JSON.parse('{"__proto__":"x","constructor":"y","prototype":"z","ok":"1"}');
	const out = safeAttributes(input);
	expect(out).toEqual({ ok: "1" });
	expect(Object.keys(out)).toEqual(["ok"]);
});

test("buildTelemetryOptions omits tracesSampleRate and tracesSampler when TELEMETRY is bound", () => {
	expect(buildTelemetryOptions({})).toBeUndefined();
	const opts = buildTelemetryOptions({
		TELEMETRY: { fetch: async () => new Response(null, { status: 202 }) },
		CF_VERSION_METADATA: { id: "0f9e8d7c-1111-4222-8333-444455556666" },
		ENVIRONMENT: "staging",
	});
	expect(opts).toBeDefined();
	expect(opts!.cacheClient).toBe(false);
	expect("tracesSampleRate" in opts!).toBe(false);
	expect("tracesSampler" in opts!).toBe(false);
	expect(opts!.dataCollection).toEqual({
		userInfo: false,
		cookies: false,
		httpHeaders: false,
		httpBodies: [],
		urlQueryParams: false,
		graphQL: { document: false, variables: false },
		genAI: { inputs: false, outputs: false },
		mcp: { inputs: false, outputs: false },
		databaseQueryData: false,
		queues: false,
		stackFrameVariables: false,
		frameContextLines: 0,
	});
	expect(opts!.beforeSend).toBe(scrubEvent);

	// Confirm via Sentry's own resolveDataCollectionOptions path that every category is disabled.
	const client = Sentry._INTERNAL_init(opts!);
	try {
		expect(client).toBeDefined();
		const resolved = client!.getDataCollectionOptions();
		expect(resolved).toEqual({
			userInfo: false,
			cookies: false,
			httpHeaders: { request: false, response: false },
			httpBodies: [],
			urlQueryParams: false,
			graphQL: { document: false, variables: false },
			genAI: { inputs: false, outputs: false },
			mcp: { inputs: false, outputs: false },
			databaseQueryData: false,
			queues: false,
			stackFrameVariables: false,
			frameContextLines: 0,
		});
		const assertAllDisabled = (value: unknown) => {
			if (Array.isArray(value)) {
				expect(value).toHaveLength(0);
			} else if (value && typeof value === "object") {
				for (const v of Object.values(value)) assertAllDisabled(v);
			} else {
				expect(value === false || value === 0).toBe(true);
			}
		};
		assertAllDisabled(resolved);
	} finally {
		client?.dispose();
	}
});

test("buildTelemetryOptions disables client caching so consecutive invocations use their own TELEMETRY fetcher and metadata", async () => {
	const fetch1Calls: string[] = [];
	const fetch2Calls: string[] = [];
	const opts1 = buildTelemetryOptions({
		TELEMETRY: {
			fetch: async (input) => {
				fetch1Calls.push(String(input));
				return new Response(null, { status: 202 });
			},
		},
		CF_VERSION_METADATA: { id: "rel-1" },
		ENVIRONMENT: "staging",
	});
	const opts2 = buildTelemetryOptions({
		TELEMETRY: {
			fetch: async (input) => {
				fetch2Calls.push(String(input));
				return new Response(null, { status: 202 });
			},
		},
		CF_VERSION_METADATA: { id: "rel-2" },
		ENVIRONMENT: "production",
	});
	expect(opts1).toBeDefined();
	expect(opts2).toBeDefined();

	const client1 = Sentry._INTERNAL_init(opts1!);
	const client2 = Sentry._INTERNAL_init(opts2!);
	try {
		expect(client1).toBeDefined();
		expect(client2).toBeDefined();
		expect(client1).not.toBe(client2);
		expect(client1!.isCachedClient).toBe(false);
		expect(client2!.isCachedClient).toBe(false);
		expect(client2!.getOptions().environment).toBe("production");
		expect(client2!.getOptions().release).toBe("rel-2");

		client2!.captureException(new Error("boom"));
		await client2!.flush(2000);
		expect(fetch2Calls.length).toBeGreaterThanOrEqual(1);
		expect(fetch1Calls).toHaveLength(0);
	} finally {
		await client1?.dispose();
		await client2?.dispose();
	}
});

test("scrubEvent preserves contexts.trace and drops other contexts", () => {
	const trace = {
		trace_id: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
		span_id: "bbbbbbbbbbbbbbbb",
	};
	const scrubbed = scrubEvent({
		event_id: "c".repeat(32),
		contexts: {
			trace,
			device: { name: "laptop" },
			os: { name: "linux" },
		},
	} as unknown as ErrorEvent);
	expect(scrubbed.contexts).toEqual({ trace });
});

test("scrubText, templatePath, and safeAttributes meet 50ms ReDoS ceiling on 64 KiB inputs", () => {
	const adversarial = [
		"token.".repeat(10922),
		"a".repeat(65536),
		"1:".repeat(32768),
		"/ab".repeat(21845),
		"a.".repeat(32768) + "!",
		"https://".repeat(8192),
		"https://a.b/".repeat(5461),
	];
	for (const input of adversarial) {
		const t0 = performance.now();
		scrubText(input);
		scrubText(input, 65536);
		templatePath(input);
		safeAttributes({ ["k".repeat(48)]: input });
		const elapsed = performance.now() - t0;
		expect(elapsed).toBeLessThan(50);
	}
});

test("scrubLog handles hostile non-primitive message without throwing", () => {
	const hostile = { toString: 1, valueOf: 2 };
	const out = scrubLog({ level: "error", message: hostile } as unknown as Log);
	expect(out.message).toBe('{"toString":1,"valueOf":2}');
	const nullProto = Object.create(null) as Record<string, unknown>;
	nullProto.note = "ok";
	expect(scrubLog({ level: "info", message: nullProto } as unknown as Log).message).toBe(
		'{"note":"ok"}',
	);
	expect(scrubLog({ level: "info", message: null } as unknown as Log).message).toBe("");
});
