import type { JobSpec } from "./contracts.ts";
import type { JobReport } from "./gateway.ts";

// What to do about one job each time its Durable Object wakes. Pure, so it runs
// in plain Node tests; worker.ts does what it says.

/**
 * How long one alarm holds the Durable Object open watching its container. A Durable Object with nothing in
 * flight is evicted within seconds, and a container it started goes with it, so something must always be in
 * flight: the alarm waits on the container (up to this long, well inside an alarm's wall-time limit), then
 * sets the next alarm and looks again.
 */
export const WATCH_MS = 10 * 60 * 1000;

/** A container that exits without reporting is started again this many times in all. */
export const MAX_ATTEMPTS = 3;

/** No job is allowed longer than this. */
export const MAX_RUNTIME_MS = 12 * 60 * 60 * 1000;

export interface JobState {
	spec: JobSpec;
	status: "running" | "complete" | "failed";
	/** Containers started for this job so far. */
	attempts: number;
	startedAt: number;
	report?: JobReport;
	error?: string;
	finishedAt?: number;
}

export type Step = { do: "wait" } | { do: "complete" } | { do: "fail"; error: string } | { do: "restart" } | { do: "none" };

export const decide = (state: JobState, containerRunning: boolean, now: number): Step => {
	if (state.status !== "running") return { do: "none" };
	if (state.report) return state.report.ok ? { do: "complete" } : { do: "fail", error: state.report.error ?? "the job reported failure" };
	if (now - state.startedAt > MAX_RUNTIME_MS) return { do: "fail", error: `the job ran for more than ${MAX_RUNTIME_MS / 3_600_000} hours` };
	if (containerRunning) return { do: "wait" };
	if (state.attempts < MAX_ATTEMPTS) return { do: "restart" };
	return { do: "fail", error: `the container exited ${state.attempts} times without finishing the job (out of memory or disk is the usual cause)` };
};
