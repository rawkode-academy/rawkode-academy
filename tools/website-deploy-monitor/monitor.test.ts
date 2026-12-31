import { describe, expect, it } from "bun:test";
import {
	ACTIVE_GRACE_MS,
	BUILDS_URL,
	checkDeploy,
	type CiCheck,
	evaluateChecks,
	MAX_AGE_MS,
	MAX_FUTURE_SKEW_MS,
	MAX_TEXT_LEN,
	parseChecksPayload,
	TARGET_PIPELINE,
	TARGET_PROJECT,
	TARGET_REF,
} from "./monitor.ts";

const HOUR = 3_600_000;
const MINUTE = 60_000;
const NOW = Date.parse("2026-12-31T05:47:00Z");
const CONTROL_CHAR_RE = /[\x00-\x1f\x7f]/;

const makeCheck = (overrides: Partial<CiCheck> = {}): CiCheck => ({
	ref_name: TARGET_REF,
	project_name: TARGET_PROJECT,
	pipeline_name: TARGET_PIPELINE,
	head_sha: "928ca69f8dd64c5ba289bbbf5c06a0304b1d4553",
	active_run_id: "run_01mb6haq6a85tpnfedyma7x80t",
	state: "passed",
	summary: "1 task(s) passed",
	updated_at_ms: NOW - 20 * MINUTE,
	...overrides,
});

describe("Tartan website deploy monitor", () => {
	it("targets the dedicated daily pipeline", () => {
		expect(TARGET_PIPELINE).toBe("daily");
	});

	it("passes when a non-skipped Tartan deploy succeeded within 26 hours", () => {
		const recent = evaluateChecks([makeCheck()], NOW);
		expect(recent.ok).toBe(true);
		if (recent.ok) {
			expect(recent.runId).toBe("run_01mb6haq6a85tpnfedyma7x80t");
			expect(recent.message).toMatch(/healthy.*state=passed.*20m ago/);
		}

		const atBoundary = evaluateChecks(
			[makeCheck({ updated_at_ms: NOW - MAX_AGE_MS })],
			NOW,
		);
		expect(atBoundary.ok).toBe(true);
	});

	it("passes while an active deploy is within the grace window and fails when stuck", () => {
		for (const state of ["queued", "dispatching", "running"]) {
			const active = evaluateChecks(
				[makeCheck({ state, updated_at_ms: NOW - 15 * MINUTE })],
				NOW,
			);
			expect(active.ok).toBe(true);
		}

		const stuck = evaluateChecks(
			[makeCheck({ state: "running", updated_at_ms: NOW - ACTIVE_GRACE_MS - MINUTE })],
			NOW,
		);
		expect(stuck.ok).toBe(false);
		if (!stuck.ok) {
			expect(stuck.problem).toMatch(/has been running for 2 hours/);
			expect(stuck.runUrl).toBe(`${BUILDS_URL}/run_01mb6haq6a85tpnfedyma7x80t`);
		}
	});

	it("alerts when the latest deploy failed or was cancelled", () => {
		const failed = evaluateChecks(
			[
				makeCheck({
					state: "failed",
					summary: "runner exited with code 3",
					active_run_id: "run_01mb6fzd8m1rzxdatxab36mx4e",
				}),
			],
			NOW,
		);
		expect(failed.ok).toBe(false);
		if (!failed.ok) {
			expect(failed.problem).toBe(
				"Latest website deploy (run_01mb6fzd8m1rzxdatxab36mx4e) ended with state=failed (runner exited with code 3).",
			);
			expect(failed.runUrl).toBe(`${BUILDS_URL}/run_01mb6fzd8m1rzxdatxab36mx4e`);
		}

		const cancelled = evaluateChecks(
			[makeCheck({ state: "cancelled", summary: undefined })],
			NOW,
		);
		expect(cancelled.ok).toBe(false);
		if (!cancelled.ok) {
			expect(cancelled.problem).toMatch(/state=cancelled\.$/);
		}
	});

	it("alerts when the last passed deploy is stale or missing", () => {
		const stale = evaluateChecks(
			[makeCheck({ updated_at_ms: NOW - 28 * HOUR })],
			NOW,
		);
		expect(stale.ok).toBe(false);
		if (!stale.ok) {
			expect(stale.problem).toMatch(/28 hours ago/);
			expect(stale.runUrl).toBe(`${BUILDS_URL}/run_01mb6haq6a85tpnfedyma7x80t`);
		}

		const empty = evaluateChecks([], NOW);
		expect(empty.ok).toBe(false);
		if (!empty.ok) {
			expect(empty.problem).toMatch(/No Tartan website deploy check found/);
			expect(empty.runUrl).toBe(BUILDS_URL);
		}

		const unrelatedOnly = evaluateChecks(
			[
				makeCheck({ project_name: "rawkode-chat", pipeline_name: "default" }),
				makeCheck({ ref_name: "refs/heads/feature" }),
			],
			NOW,
		);
		expect(unrelatedOnly.ok).toBe(false);
		if (!unrelatedOnly.ok) {
			expect(unrelatedOnly.problem).toMatch(/No Tartan website deploy check found/);
		}
	});

	it("rejects passed_no_work as not proving a real deploy", () => {
		const skipped = evaluateChecks(
			[
				makeCheck({
					state: "passed_no_work",
					summary:
						"Nothing to run: everything it reads is as it was at 928ca69, which is live",
				}),
			],
			NOW,
		);
		expect(skipped.ok).toBe(false);
		if (!skipped.ok) {
			expect(skipped.problem).toMatch(/passed_no_work/);
			expect(skipped.problem).toMatch(/skipped push/);
			expect(skipped.runUrl).toBe(`${BUILDS_URL}/run_01mb6haq6a85tpnfedyma7x80t`);
		}
	});

	it("fails closed on HTTP errors, network failures, invalid JSON, and malformed payloads", async () => {
		const http500 = await checkDeploy({
			now: NOW,
			fetchFn: async () => new Response("boom", { status: 500 }),
		});
		expect(http500.ok).toBe(false);
		if (!http500.ok) {
			expect(http500.problem).toMatch(/HTTP 500/);
			expect(http500.runUrl).toBe(BUILDS_URL);
		}

		const http401 = await checkDeploy({
			now: NOW,
			fetchFn: async () => new Response("unauthorized", { status: 401 }),
		});
		expect(http401.ok).toBe(false);
		if (!http401.ok) expect(http401.problem).toMatch(/HTTP 401/);

		const netErr = await checkDeploy({
			now: NOW,
			fetchFn: async () => {
				throw new Error("ECONNRESET");
			},
		});
		expect(netErr.ok).toBe(false);
		if (!netErr.ok) expect(netErr.problem).toMatch(/ECONNRESET/);

		const badJson = await checkDeploy({
			now: NOW,
			fetchFn: async () =>
				new Response("not-json", {
					status: 200,
					headers: { "content-type": "application/json" },
				}),
		});
		expect(badJson.ok).toBe(false);

		const nonArray = await checkDeploy({
			now: NOW,
			fetchFn: async () =>
				new Response(JSON.stringify({ checks: [] }), { status: 200 }),
		});
		expect(nonArray.ok).toBe(false);
		if (!nonArray.ok) expect(nonArray.problem).toMatch(/Expected JSON array/);

		expect(() => parseChecksPayload([null])).toThrow(/index 0/);
		expect(() => parseChecksPayload(["bad"])).toThrow(/index 0/);

		const missingFields = evaluateChecks(
			[makeCheck({ state: undefined })],
			NOW,
		);
		expect(missingFields.ok).toBe(false);
		if (!missingFields.ok) {
			expect(missingFields.problem).toMatch(/missing or invalid state\/updated_at_ms/);
		}

		const badTimestamp = evaluateChecks(
			[makeCheck({ updated_at_ms: Number.NaN })],
			NOW,
		);
		expect(badTimestamp.ok).toBe(false);
		if (!badTimestamp.ok) {
			expect(badTimestamp.problem).toMatch(/missing or invalid state\/updated_at_ms/);
		}
	});

	it("disables redirects and caching on fetch calls", async () => {
		let seenInit: RequestInit | undefined;
		const res = await checkDeploy({
			now: NOW,
			fetchFn: async (_url, init) => {
				seenInit = init;
				return new Response(JSON.stringify([makeCheck()]), { status: 200 });
			},
		});
		expect(res.ok).toBe(true);
		expect(seenInit?.redirect).toBe("manual");
		expect(seenInit?.cache).toBe("no-store");
	});

	it("rejects 302, 307, and opaqueredirect responses", async () => {
		for (const status of [302, 307]) {
			const redirected = await checkDeploy({
				now: NOW,
				fetchFn: async () =>
					new Response(null, {
						status,
						headers: { location: "https://example.invalid/" },
					}),
			});
			expect(redirected.ok).toBe(false);
			if (!redirected.ok) {
				expect(redirected.problem).toContain(`Unexpected HTTP ${status} redirect`);
				expect(redirected.runUrl).toBe(BUILDS_URL);
			}
		}

		const opaque = await checkDeploy({
			now: NOW,
			fetchFn: async () =>
				({
					type: "opaqueredirect",
					status: 0,
					ok: false,
				}) as Response,
		});
		expect(opaque.ok).toBe(false);
		if (!opaque.ok) {
			expect(opaque.problem).toContain("Unexpected HTTP 0 redirect");
			expect(opaque.runUrl).toBe(BUILDS_URL);
		}
	});

	it("survives non-stringifiable rejections and sanitizes error messages", async () => {
		for (const thrown of [{ toString: 1, valueOf: 2 }, Object.create(null)]) {
			const result = await checkDeploy({
				now: NOW,
				fetchFn: async () => {
					throw thrown;
				},
			});
			expect(result.ok).toBe(false);
			if (!result.ok) {
				expect(result.problem).toContain("non-stringifiable error");
				expect(result.runUrl).toBe(BUILDS_URL);
			}
		}

		const noisyErr = await checkDeploy({
			now: NOW,
			fetchFn: async () => {
				throw new Error(`boom\n\x1b[31m${"x".repeat(500)}`);
			},
		});
		expect(noisyErr.ok).toBe(false);
		if (!noisyErr.ok) {
			expect(CONTROL_CHAR_RE.test(noisyErr.problem)).toBe(false);
			const match = noisyErr.problem.match(/\((.*)\)\.$/);
			expect(match?.[1]?.length).toBeLessThanOrEqual(MAX_TEXT_LEN);
		}
	});

	it("rejects malformed active_run_id values without leaking them into runUrl or output", () => {
		for (const badId of [
			"../../evil",
			"run_01mb6haq6a85tpnfedyma7x80t\nFAKE\x1b[31m",
		]) {
			const result = evaluateChecks(
				[makeCheck({ state: "failed", active_run_id: badId })],
				NOW,
			);
			expect(result.ok).toBe(false);
			if (!result.ok) {
				expect(result.runUrl).toBe(BUILDS_URL);
				expect(result.problem).toContain("(unknown)");
				expect(CONTROL_CHAR_RE.test(result.problem)).toBe(false);
				expect(result.problem).not.toContain("evil");
				expect(result.problem).not.toContain("FAKE");
			}
		}
	});

	it("sanitizes and truncates oversized multiline summary and state text", () => {
		const rawSummary = `line1\nline2\r\x1b[31m${"A".repeat(2_000)}`;
		const rawState = `weird\n\x1b[33m${"S".repeat(300)}`;
		const result = evaluateChecks(
			[makeCheck({ state: rawState, summary: rawSummary })],
			NOW,
		);
		expect(result.ok).toBe(false);
		if (!result.ok) {
			expect(CONTROL_CHAR_RE.test(result.problem)).toBe(false);
			const match = result.problem.match(/state=(.*) \((.*)\)\.$/);
			expect(match).not.toBeNull();
			expect(match?.[1]?.length).toBeLessThanOrEqual(MAX_TEXT_LEN);
			expect(match?.[2]?.length).toBeLessThanOrEqual(MAX_TEXT_LEN);
			expect(match?.[2]?.endsWith("...")).toBe(true);
		}
	});

	it("rejects future updated_at_ms beyond clock skew tolerance", () => {
		const tooFarFuture = evaluateChecks(
			[makeCheck({ updated_at_ms: NOW + MAX_FUTURE_SKEW_MS + MINUTE })],
			NOW,
		);
		expect(tooFarFuture.ok).toBe(false);
		if (!tooFarFuture.ok) {
			expect(tooFarFuture.problem).toMatch(/in the future/);
		}

		const withinSkew = evaluateChecks(
			[makeCheck({ updated_at_ms: NOW + MAX_FUTURE_SKEW_MS - MINUTE })],
			NOW,
		);
		expect(withinSkew.ok).toBe(true);
	});
});
