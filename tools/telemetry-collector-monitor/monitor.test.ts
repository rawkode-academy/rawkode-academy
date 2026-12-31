import { describe, expect, it } from "bun:test";
import { checkStatus, problemWith, STATUS_URL } from "./monitor.ts";

const jsonResponse = (body: unknown, status = 200) =>
	new Response(JSON.stringify(body), {
		status,
		headers: { "content-type": "application/json" },
	});

describe("telemetry collector monitor", () => {
	it("treats HTTP 200 with status ok as healthy", () => {
		expect(problemWith(200, { status: "ok" })).toBeUndefined();
	});

	it("fails on degraded 503, unexpected status, and non-200 responses", () => {
		expect(problemWith(503, { status: "degraded" })).toMatch(/HTTP 503.*degraded/);
		expect(problemWith(500, { status: "error" })).toMatch(/HTTP 500.*error/);
		expect(problemWith(404, null)).toMatch(/HTTP 404/);
		expect(problemWith(200, { status: "other" })).toMatch(/HTTP 200.*other/);
		expect(problemWith(200, {})).toMatch(/unexpected response body/);
	});

	it("fails on invalid JSON response", async () => {
		const problem = await checkStatus(
			STATUS_URL,
			async () => new Response("not-json", { status: 200 }),
			0,
			0,
		);
		expect(problem).toMatch(/invalid JSON/);
	});

	it("retries once on transient failure and passes when recovery succeeds", async () => {
		let calls = 0;
		const problem = await checkStatus(
			STATUS_URL,
			async () => {
				calls++;
				return calls === 1
					? jsonResponse({ status: "degraded" }, 503)
					: jsonResponse({ status: "ok" }, 200);
			},
			1,
			0,
		);
		expect(calls).toBe(2);
		expect(problem).toBeUndefined();
	});

	it("fails when network errors persist across retries", async () => {
		let calls = 0;
		const problem = await checkStatus(
			STATUS_URL,
			async () => {
				calls++;
				throw new Error("connection refused");
			},
			1,
			0,
		);
		expect(calls).toBe(2);
		expect(problem).toMatch(/connection refused/);
	});

	it("passes redirect manual and cache no-store on fetch", async () => {
		let seenInit: RequestInit | undefined;
		const problem = await checkStatus(
			STATUS_URL,
			async (_input, init) => {
				seenInit = init;
				return jsonResponse({ status: "ok" }, 200);
			},
			0,
			0,
		);
		expect(problem).toBeUndefined();
		expect(seenInit?.redirect).toBe("manual");
		expect(seenInit?.cache).toBe("no-store");
	});

	it("rejects 301 and 302 redirects without parsing JSON", async () => {
		for (const status of [301, 302]) {
			const problem = await checkStatus(
				STATUS_URL,
				async () =>
					new Response(JSON.stringify({ status: "ok" }), {
						status,
						headers: { location: "https://example.invalid/ok" },
					}),
				0,
				0,
			);
			expect(problem).toBe(`Telemetry collector /status returned unexpected redirect HTTP ${status}.`);
		}
	});

	it("fails cleanly on TimeoutError and AbortError", async () => {
		for (const error of [
			new DOMException("The operation was aborted due to timeout", "TimeoutError"),
			new DOMException("aborted", "AbortError"),
		]) {
			const problem = await checkStatus(
				STATUS_URL,
				async () => {
					throw error;
				},
				0,
				0,
			);
			expect(problem).toContain(error.message);
		}
	});

	it("sanitizes and truncates body.status to printable ASCII <= 64 chars", () => {
		expect(problemWith(200, { status: "ok\n" })).toBe(
			"Telemetry collector /status returned HTTP 200 (status: ok).",
		);
		const longStatus = `bad\n\t\x00${"x".repeat(100)}`;
		const msg = problemWith(503, { status: longStatus });
		expect(msg).toBeDefined();
		const match = /\(status: (.*)\)\.$/.exec(msg ?? "");
		expect(match).not.toBeNull();
		expect(match![1]!.length).toBe(64);
		expect(/^[\x20-\x7e]+$/.test(match![1]!)).toBe(true);
		expect(problemWith(503, { status: "\x00\n\t" })).toBe(
			"Telemetry collector /status returned HTTP 503 with an unexpected response body.",
		);
	});
});
