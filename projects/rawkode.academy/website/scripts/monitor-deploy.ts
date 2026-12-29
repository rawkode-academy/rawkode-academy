// Run with `bun scripts/monitor-deploy.ts`: exits 1 with the problem printed last, 0 when healthy.
// A Tartan pipeline (`monitor` in env.cue) runs it each morning, after the daily
// website deploy. The website's pages are built from the API gateway at deploy
// time, so a daily deploy that failed or never started leaves content stale.
// It reads the workflow's public run list (no secrets); Tartan's scheduleIssues
// opens, updates and closes the issue.

const RUNS_URL =
	"https://api.github.com/repos/rawkode-academy/rawkode-academy/actions/workflows/rawkode-academy-website-default.yml/runs?event=schedule&status=success&per_page=1";
const WORKFLOW_URL =
	"https://github.com/rawkode-academy/rawkode-academy/actions/workflows/rawkode-academy-website-default.yml";

/** The daily deploy is scheduled for 05:17 UTC; the first one is 2026-12-30. */
export const SCHEDULE_STARTS = Date.parse("2026-12-30T05:17:00Z");
const HOUR = 3_600_000;
/** A daily run plus two hours of slack. */
export const MAX_AGE_MS = 26 * HOUR;
/** The daily run needs about 8 minutes; the first one is due well before this. */
const GRACE_MS = 4 * HOUR;

export type Runs = { workflow_runs?: { updated_at?: string }[] };

// undefined: healthy, or the schedule is not due yet. Otherwise the problem.
export function problemWith(runs: Runs | undefined, now: number): string | undefined {
	if (now < SCHEDULE_STARTS + GRACE_MS) return undefined;
	const updated = runs?.workflow_runs?.[0]?.updated_at;
	const at = updated ? Date.parse(updated) : Number.NaN;
	if (Number.isNaN(at)) {
		return "No successful scheduled website deploy found. The static pages (videos, shows, changelog and so on) are not rebuilt from the latest content.";
	}
	const hours = Math.floor((now - at) / HOUR);
	if (now - at > MAX_AGE_MS) {
		return `The last successful scheduled website deploy was ${hours} hours ago (expected daily at 05:17 UTC). The static pages are not rebuilt from the latest content.`;
	}
	return undefined;
}

if (import.meta.main) {
	let runs: Runs | undefined;
	try {
		const response = await fetch(RUNS_URL, {
			headers: { accept: "application/vnd.github+json", "user-agent": "tartan-monitor" },
			signal: AbortSignal.timeout(30000),
		});
		if (!response.ok) throw new Error(`HTTP ${response.status}`);
		runs = (await response.json()) as Runs;
	} catch (error) {
		// A GitHub outage is not a deploy problem; the next run checks again.
		console.log(`Reading the workflow runs failed (${error instanceof Error ? error.message : String(error)}); not alerting.`);
		process.exit(0);
	}
	const problem = process.env.MONITOR_FORCE_PROBLEM
		? `Forced test failure (${process.env.MONITOR_FORCE_PROBLEM}). Nothing is wrong with the website deploy.`
		: problemWith(runs, Date.now());
	if (!problem) {
		console.log("The daily website deploy is on schedule.");
		process.exit(0);
	}
	console.error(`\nPROBLEM: ${problem}\n\nWorkflow: ${WORKFLOW_URL}`);
	process.exit(1);
}
