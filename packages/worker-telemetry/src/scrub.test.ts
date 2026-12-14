import { expect, test } from "bun:test";
import { safeAttributes, scrubText, templatePath } from "./scrub";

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
