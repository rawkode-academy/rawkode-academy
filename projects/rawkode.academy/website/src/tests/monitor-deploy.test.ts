import { describe, expect, it } from "vitest";
import {
	MAX_AGE_MS,
	problemWith,
	SCHEDULE_STARTS,
} from "../../scripts/monitor-deploy";

const HOUR = 3_600_000;
const run = (at: number) => ({
	workflow_runs: [{ updated_at: new Date(at).toISOString() }],
});

describe("daily deploy monitor", () => {
	it("stays quiet until the first scheduled deploy is due", () => {
		expect(problemWith({ workflow_runs: [] }, SCHEDULE_STARTS + HOUR)).toBe(
			undefined,
		);
	});

	it("passes when the last scheduled deploy succeeded within 26 hours", () => {
		const now = SCHEDULE_STARTS + 28 * HOUR;
		expect(problemWith(run(now - 4 * HOUR), now)).toBeUndefined();
		expect(problemWith(run(now - MAX_AGE_MS), now)).toBeUndefined();
	});

	it("fails when the last success is older than 26 hours (a failed or missed day)", () => {
		const now = SCHEDULE_STARTS + 52 * HOUR;
		expect(problemWith(run(now - 28 * HOUR), now)).toMatch(/28 hours ago/);
	});

	it("fails when there is no successful scheduled deploy once one is due", () => {
		const now = SCHEDULE_STARTS + 6 * HOUR;
		expect(problemWith({ workflow_runs: [] }, now)).toMatch(/No successful/);
		expect(problemWith(undefined, now)).toMatch(/No successful/);
	});
});
