import assert from "node:assert/strict";
import { test } from "node:test";
import { findDrift, lagCutoff, lakeTotals, publicCountsAsOf, publicCountsSql } from "../src/reconcile.ts";
import { GoogleClient } from "../src/google.ts";
import { ServiceError } from "../src/domain.ts";

const lake = new Map([["aaaaaaaaaaa", 1000], ["bbbbbbbbbbb", 250], ["ccccccccccc", 40]]);

test("a video the lake undercounts beyond the tolerance drifts; small gaps and lake lag do not", () => {
  const youtube = new Map([["aaaaaaaaaaa", 1040], ["bbbbbbbbbbb", 1250], ["ccccccccccc", 60], ["ddddddddddd", 900]]);
  assert.deepEqual(findDrift(["aaaaaaaaaaa", "bbbbbbbbbbb", "ccccccccccc", "ddddddddddd", "eeeeeeeeeee"], lake, youtube), [
    { videoId: "bbbbbbbbbbb", lake: 250, youtube: 1250 },
    // never seen by the lake: a new or newly mapped video
    { videoId: "ddddddddddd", lake: 0, youtube: 900 },
  ]);
});

test("a video YouTube does not report is skipped, and the lake counting more is not drift", () => {
  assert.deepEqual(findDrift(["aaaaaaaaaaa", "zzzzzzzzzzz"], lake, new Map([["aaaaaaaaaaa", 10]])), []);
});

test("the lake query's rows become per-video totals, as objects or as arrays with a schema", async () => {
  const answer = (body: unknown, status = 200) => async () => Response.json(body, { status });
  const basin = { accountId: "acct", bucket: "bucket", token: "t" };
  const asObjects = await lakeTotals(basin, answer({ success: true, result: { rows: [{ video: "aaaaaaaaaaa", views: 5 }] } }) as typeof fetch);
  assert.deepEqual([...asObjects], [["aaaaaaaaaaa", 5]]);
  const asArrays = await lakeTotals(basin, answer({ result: { schema: [{ name: "video" }, { name: "views" }], rows: [["bbbbbbbbbbb", 7]] } }) as typeof fetch);
  assert.deepEqual([...asArrays], [["bbbbbbbbbbb", 7]]);
  await assert.rejects(lakeTotals(basin, answer({}, 401) as typeof fetch), (error: unknown) => error instanceof ServiceError && error.code === "basin_error");
});

test("public view counts are read 50 videos to a call", async () => {
  const calls: string[] = [];
  const fetcher = (async (input: URL | string) => {
    const url = new URL(String(input));
    if (url.hostname === "oauth2.googleapis.com") return Response.json({ access_token: "x" });
    calls.push(url.searchParams.get("id")!);
    return Response.json({ items: url.searchParams.get("id")!.split(",").map(id => ({ id, statistics: { viewCount: "12" } })) });
  }) as typeof fetch;
  const google = new GoogleClient({ clientId: "a", clientSecret: "b", refreshToken: "c" }, "chan", fetcher);
  const ids = Array.from({ length: 120 }, (_, n) => `v${String(n).padStart(10, "0")}`);
  const counts = await google.videoViewCounts(ids);
  assert.equal(counts.size, 120);
  assert.deepEqual(calls.map(call => call.split(",").length), [50, 50, 20]);
  assert.equal(counts.get(ids[0]!), 12);
});

// A video getting about 150 views a day. The lake holds days up to three days
// ago; the public count has moved on.
const growing = { lakeNow: 1000, publicToday: 1450, publicThreeDaysAgo: 1000 };

test("the 28 December false alarm: a lake three days behind a busy video is not drift against the count from three days earlier", () => {
  const id = "7FA9h9GC8Ws";
  // Compared with today's count (the old check) the lake is 31% short and alerts.
  assert.equal(findDrift([id], new Map([[id, growing.lakeNow]]), new Map([[id, growing.publicToday]])).length, 1);
  // Compared with the count from three days ago it agrees.
  assert.deepEqual(findDrift([id], new Map([[id, growing.lakeNow]]), new Map([[id, growing.publicThreeDaysAgo]])), []);
});

test("real drift still alerts: a lake short of the count from three days ago, or empty for a video that had views", () => {
  const earlier = new Map([["aaaaaaaaaaa", 1000], ["bbbbbbbbbbb", 500]]);
  assert.deepEqual(findDrift(["aaaaaaaaaaa", "bbbbbbbbbbb", "ccccccccccc"], new Map([["aaaaaaaaaaa", 400], ["bbbbbbbbbbb", 495]]), earlier), [
    { videoId: "aaaaaaaaaaa", lake: 400, youtube: 1000 },
  ]);
  assert.deepEqual(findDrift(["bbbbbbbbbbb"], new Map(), earlier), [{ videoId: "bbbbbbbbbbb", lake: 0, youtube: 500 }]);
});

test("a video with no count from three days ago, such as a new one, is not compared yet", () => {
  assert.deepEqual(findDrift(["newvideo0001"], new Map(), new Map([["aaaaaaaaaaa", 5]])), []);
});

test("the earlier count is the latest recorded at or before three days ago, with an hour's slack for the sync's own start", async () => {
  const now = new Date("2026-12-28T08:17:55.000Z");
  assert.equal(lagCutoff(now), "2026-12-25T09:17:55.000Z");
  assert.match(publicCountsSql(lagCutoff(now)), /event_type = 'youtube.video_stats'[\s\S]*fetchedAt'\) <= '2026-12-25T09:17:55.000Z'/);
  let sent = "";
  const fetcher = (async (_url: string, init: RequestInit) => { sent = String(JSON.parse(String(init.body)).query); return Response.json({ result: { rows: [{ video: "aaaaaaaaaaa", views: 128 }] } }); }) as unknown as typeof fetch;
  const counts = await publicCountsAsOf({ accountId: "acct", bucket: "bucket", token: "t" }, lagCutoff(now), fetcher);
  assert.deepEqual([...counts], [["aaaaaaaaaaa", 128]]);
  assert.equal(sent, publicCountsSql("2026-12-25T09:17:55.000Z"));
});
