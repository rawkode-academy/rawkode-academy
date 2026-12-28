// What the scheduled monitors read from the Worker's public /status (workflow
// states and error messages, no data or secrets) and when that is a problem.
// A Tartan pipeline runs run-monitor.ts; it exits 1 with the problem as its last
// output, and Tartan's scheduleIssues opens, updates and closes the issue.

export const STATUS_URL = "https://rawkode-academy-youtube-analytics.rawkodeacademy.workers.dev/status";

type Reconcile = {
  error?: string; persistentCount?: number; persistent?: { videoId: string; lake: number; youtube: number }[];
  unreportedPersistentCount?: number; unreportedPersistent?: string[];
};
export type Status = {
  sync?: { status?: string; error?: string; reconcile?: Reconcile } | null;
  backfill?: { status?: string; error?: string } | null;
};

const consent = "Run `cuenv task consent` in `projects/rawkode.academy/platform/youtube-control`: it renews the Google grant in Infisical and redeploys.";
const watch = (id: string) => `https://www.youtube.com/watch?v=${id}`;

// Today's sync, or the initial backfill, failed. undefined: healthy.
export function syncProblem(status: Status | undefined): string | undefined {
  if (!status) return `The Worker's status endpoint didn't answer (${STATUS_URL}). Check the latest run of the rawkode-academy-platform-youtube-control-default pipeline.`;
  const sync = status.sync?.status ?? "missing";
  const syncError = status.sync?.error ?? "";
  const backfill = status.backfill?.status ?? "missing";
  const backfillError = status.backfill?.error ?? "";
  let problem: string | undefined;
  if (sync !== "complete") problem = `Today's sync is \`${sync}\`${syncError ? `: ${syncError}` : ""}`;
  else if (backfill === "errored" || backfill === "terminated") problem = `The initial backfill is \`${backfill}\`${backfillError ? `: ${backfillError}` : ""}. Restart it with \`cuenv task backfill -e production\`.`;
  if (problem && `${syncError}${backfillError}`.includes("reauthorization_required")) problem += `\n\n**Google no longer accepts the stored authorization.** ${consent}`;
  return problem;
}

// The sync's reconciliation, only when the sync itself completed.
// The lake is compared with YouTube's public counts from three days earlier.
export function driftProblem(status: Status | undefined): string | undefined {
  if (!status || status.sync?.status !== "complete") return undefined;
  const reconcile = status.sync.reconcile ?? {};
  const parts: string[] = [];
  if (reconcile.error) parts.push(`The daily reconciliation against YouTube could not run: ${reconcile.error}`);
  else if ((reconcile.persistentCount ?? 0) > 0) {
    const list = (reconcile.persistent ?? []).map(drift => `- ${watch(drift.videoId)}: lake ${drift.lake}, YouTube ${drift.youtube} three days earlier`).join("\n");
    parts.push(`${reconcile.persistentCount} video(s) were already below YouTube's public view count from three days earlier yesterday, and a heal backfill ran since. The lake still undercounts them (worst first, at most 20 listed):\n\n${list}\n\nCheck the heal run: \`youtube-analytics-backfill\` instances \`heal-<date>\`.`);
  }
  if ((reconcile.unreportedPersistentCount ?? 0) > 0) {
    const list = (reconcile.unreportedPersistent ?? []).map(id => `- ${watch(id)}`).join("\n");
    parts.push(`${reconcile.unreportedPersistentCount} video(s) have been missing from YouTube's own statistics for two syncs running (private, deleted or a wrong ID), so they can't be compared (at most 20 listed):\n\n${list}`);
  }
  return parts.length ? parts.join("\n\n") : undefined;
}

export const monitors = { sync: syncProblem, drift: driftProblem } as const;
