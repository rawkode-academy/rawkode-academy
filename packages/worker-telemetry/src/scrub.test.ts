import { expect, test } from "bun:test";
import type { ErrorEvent, Log } from "@sentry/cloudflare";
import { scrubEvent, scrubLog } from "./index";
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
