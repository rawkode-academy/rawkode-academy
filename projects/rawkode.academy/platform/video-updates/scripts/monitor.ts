// Run with `bun scripts/monitor.ts`: exits 1 with the problem printed last, 0 when healthy or not live yet.
// What the scheduled monitor reads from the video-updates Worker's public
// /status (counts and times only, no secrets) and when that is a problem. A
// Tartan pipeline runs run-monitor.ts; it exits 1 with the problem as its last
// output, and Tartan's scheduleIssues opens, updates and closes the issue.

const STATUS_URL = "https://platform-video-updates.rawkodeacademy.workers.dev/status";

type Status = { rollbackFailed?: number | null; stuck?: number; failedLast24h?: number; unpublishedEvents?: number };

// undefined: healthy, or the Worker isn't live yet. The first problem found wins, worst first.
export function problemWith(status: Status | undefined): string | undefined {
  if (!status || status.rollbackFailed == null) return undefined;
  if (status.rollbackFailed !== 0) return `${status.rollbackFailed} video update(s) failed and could not be rolled back: the databases may disagree for those videos. Find them in the Worker's logs in Grafana (\`"operation":"video-update"\`, \`rollbackFailed\`); each stored the rows from before the update.`;
  if (status.stuck) return `${status.stuck} video update(s) have been queued or running for over 30 minutes. Look at the \`update-video\` Workflow instances in the Cloudflare dashboard.`;
  if (status.unpublishedEvents) return `${status.unpublishedEvents} committed video update(s) never published their event, so YouTube has not been pushed. The daily sync still catches the change.`;
  if (status.failedLast24h) return `${status.failedLast24h} video update(s) failed in the last 24 hours and were rolled back cleanly. Look at the Worker's logs in Grafana for \`"operation":"video-update"\`.`;
  return undefined;
}

if (import.meta.main) {
  let status: Status | undefined;
  try {
    const response = await fetch(STATUS_URL, { signal: AbortSignal.timeout(30000) });
    if (!response.ok) throw new Error(`HTTP ${response.status}`);
    status = await response.json() as Status;
  } catch (error) { console.log(`Reading ${STATUS_URL} failed (${error instanceof Error ? error.message : String(error)}); the Worker isn't live, not alerting.`); }

  // Set in env.cue for the one-off proof that a failing scheduled run opens a Tartan issue and the next pass closes it.
  const problem = process.env.MONITOR_FORCE_PROBLEM ? `Forced test failure (${process.env.MONITOR_FORCE_PROBLEM}). Nothing is wrong with video updates.` : problemWith(status);
  if (!problem) { console.log("Video updates are clean."); process.exit(0); }
  console.error(`\nPROBLEM: ${problem}\n\nStatus: ${STATUS_URL}`);
  process.exit(1);
}
