// What the scheduled monitor reads from the sync Worker's public /status
// (counts and times only, no secrets) and when that is a problem. A Tartan
// pipeline runs run-monitor.ts; it exits 1 with the problem as its last output,
// and Tartan's scheduleIssues opens, updates and closes the issue.

export const STATUS_URL = "https://rawkode-academy-youtube-sync.rawkodeacademy.workers.dev/status";
const STALE_HOURS = 30;

export type Status = { latestPlan?: { createdAt?: string; summary?: { DRIFT?: number; ERROR?: number } } | null; deadLetters?: number };

// undefined: healthy, or nothing to say yet.
export function problemWith(status: Status | undefined, now = new Date()): string | undefined {
  // Quiet until the first plan has run: before the one-off setup (bootstrap apply,
  // consent) the Worker isn't deployed or has no plan.
  const created = status?.latestPlan?.createdAt;
  if (!status || !created) return undefined;
  let problem: string | undefined;
  if (now.getTime() - Date.parse(created) > STALE_HOURS * 3600000) {
    problem = `The latest plan ran at ${created}, over ${STALE_HOURS} hours ago. The daily plan is failing; look at the Worker's logs in Grafana. If it says \`reauthorization_required\`, run \`cuenv task consent\` in \`projects/rawkode.academy/platform/youtube-sync\`.`;
  } else {
    const drift = status.latestPlan?.summary?.DRIFT ?? 0;
    const errors = status.latestPlan?.summary?.ERROR ?? 0;
    if (drift !== 0 || errors !== 0) problem = `The latest plan has ${drift} video(s) edited in Studio since the last sync (DRIFT) and ${errors} error(s). Run the \`rawkode-academy-platform-youtube-sync-plan\` pipeline for the report.`;
  }
  // Writes run through a queue; a video it gave up on needs a person. This
  // clears itself once that video is written successfully.
  const dead = status.deadLetters ?? 0;
  if (dead !== 0 && !problem) problem = `${dead} video(s) failed to sync and the queue gave up on them (retries used up, or an error retrying can't fix). Look at the Worker's logs in Grafana for \`"operation":"queue"\` and \`dead\`, fix the cause, then plan and apply again.`;
  return problem;
}
