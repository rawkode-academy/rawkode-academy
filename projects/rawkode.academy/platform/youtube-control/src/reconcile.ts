import { ServiceError } from "./domain.ts";

// The daily check that the lake agrees with YouTube. The lake's lifetime views
// for a video (the latest observation of each day, summed) are compared with
// the public count from the Data API. A video the lake undercounts is
// backfilled; one still undercounted the next day raises the alert.
//
// The Analytics API publishes a day's views about three days late, so the lake
// can never hold today's public count. It is compared with the public count
// recorded LAG_DAYS ago (the `youtube.video_stats` events the sync stores), which the
// lake should have caught up with. A video with no count that old, such as one
// published in the last three days, is not compared yet.

export const LAG_DAYS = 3;
// The sync records each day's counts a minute or so after its own start, so
// the count from exactly LAG_DAYS ago would just miss a cutoff set at the
// sync's start. An hour of slack picks it up.
const CUTOFF_SLACK_MS = 3600000;
// The public count includes views the Analytics API reports differently, so
// allow 5% plus a small floor.
export const TOLERANCE_RATIO = 0.05;
export const TOLERANCE_FLOOR = 25;

export type Drift = { videoId: string; lake: number; youtube: number };
export type Basin = { accountId: string; bucket: string; token: string };

export const LAKE_TOTALS_SQL = `
SELECT video, SUM(views) AS views FROM (
  SELECT json_get_str(value, 'data', 'video') AS video,
    json_get_int(value, 'data', 'views') AS views,
    ROW_NUMBER() OVER (PARTITION BY json_get_str(value, 'data', 'video'), json_get_str(value, 'data', 'day') ORDER BY json_get_str(value, 'data', 'fetchedAt') DESC) AS rn
  FROM analytics.events_archive
  WHERE event_source = 'rawkode-academy-youtube' AND event_type = 'youtube.video_daily'
) WHERE rn = 1 GROUP BY video`;

// Each video's latest public count recorded at or before the cutoff.
export const publicCountsSql = (cutoff: string) => `
SELECT video, views FROM (
  SELECT json_get_str(value, 'data', 'video') AS video,
    json_get_int(value, 'data', 'viewCount') AS views,
    ROW_NUMBER() OVER (PARTITION BY json_get_str(value, 'data', 'video') ORDER BY json_get_str(value, 'data', 'fetchedAt') DESC) AS rn
  FROM analytics.events_archive
  WHERE event_source = 'rawkode-academy-youtube' AND event_type = 'youtube.video_stats'
    AND json_get_str(value, 'data', 'fetchedAt') <= '${cutoff}'
) WHERE rn = 1`;

export const lagCutoff = (now: Date) => new Date(now.getTime() - LAG_DAYS * 86400000 + CUTOFF_SLACK_MS).toISOString();

export const lakeTotals = (basin: Basin, fetcher?: typeof fetch) => totals(basin, LAKE_TOTALS_SQL, fetcher);
export const publicCountsAsOf = (basin: Basin, cutoff: string, fetcher?: typeof fetch) => totals(basin, publicCountsSql(cutoff), fetcher);

async function totals(basin: Basin, query: string, fetcher: typeof fetch = (...args) => fetch(...args)): Promise<Map<string, number>> {
  const response = await fetcher(`https://api.sql.cloudflarestorage.com/api/v1/accounts/${basin.accountId}/basin-sql/query/${basin.bucket}`, {
    method: "POST", signal: AbortSignal.timeout(60000), redirect: "manual",
    headers: { authorization: `Bearer ${basin.token}`, "content-type": "application/json" },
    body: JSON.stringify({ query }),
  });
  if (!response.ok) { await response.body?.cancel(); throw new ServiceError("basin_error", `Basin SQL query failed (HTTP ${response.status})`, 502, response.status); }
  const body = await response.json() as { success?: boolean; result?: { rows?: unknown; schema?: ({ name: string } | string)[] }; rows?: unknown };
  const result = body.result ?? body as { rows?: unknown; schema?: ({ name: string } | string)[] };
  const rows = result.rows;
  if (body.success === false || !Array.isArray(rows)) throw new ServiceError("basin_error", "Basin SQL returned no rows array", 502);
  const columns = (result.schema ?? []).map(column => typeof column === "string" ? column : column.name);
  const totals = new Map<string, number>();
  for (const row of rows) {
    const record = Array.isArray(row) ? Object.fromEntries(row.map((value, i) => [columns[i] ?? `col${i}`, value])) : row as Record<string, unknown>;
    if (typeof record.video === "string") totals.set(record.video, Number(record.views) || 0);
  }
  return totals;
}

// Videos the lake undercounts beyond the tolerance, against the public counts
// from LAG_DAYS ago. A video with no such count is skipped; a video the lake
// has never seen counts as zero.
export function findDrift(videoIds: string[], lake: Map<string, number>, youtube: Map<string, number>): Drift[] {
  const drift: Drift[] = [];
  for (const videoId of videoIds) {
    const published = youtube.get(videoId);
    if (published === undefined) continue;
    const stored = lake.get(videoId) ?? 0;
    if (stored < published * (1 - TOLERANCE_RATIO) - TOLERANCE_FLOOR) drift.push({ videoId, lake: stored, youtube: published });
  }
  return drift.sort((a, b) => (b.youtube - b.lake) - (a.youtube - a.lake));
}
