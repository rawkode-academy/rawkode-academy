import assert from "node:assert/strict";
import { readdir, readFile } from "node:fs/promises";
import { URL } from "node:url";
import test, { after, before } from "node:test";
import { convertV4MiniflareOptions, Miniflare } from "miniflare";
import { ServiceError } from "../src/domain.ts";
import { GoogleClient, type UploadProgress } from "../src/google.ts";
import { pacificDay, Store } from "../src/store.ts";
import { DAILY_BUDGET } from "../src/sync.ts";
import { upload, uploadState, type UploadApi, type UploadDeps } from "../src/upload.ts";

let mf: Miniflare;
before(async () => { mf = new Miniflare(convertV4MiniflareOptions({ workers: [{ name: "db", modules: true, script: "export default { fetch() { return new Response('ok'); } }", compatibilityDate: "2026-10-31", d1Databases: { DB: "uploads" } }] })); await mf.ready; });
after(async () => { await mf.dispose(); });

const SIZE = 1000;
const request = (extra: Record<string, unknown> = {}) => ({
  requestId: "review-datum-ep06-v3",
  videoId: "iu28tk3y7hmtdt4qzomt4fy9",
  sourceKey: "studio/recordings/collaboration-reviews/datum-ep06-v3-abc123/source.mp4",
  sizeBytes: SIZE,
  title: "Ask Datum Questions in Plain English | datumctl assistant | Edge Computing with Datum Cloud",
  description: "Something's broken and you want answers fast.",
  privacy: "unlisted",
  playlistId: "PLLhUzhQuYhE0",
  ...extra,
});

async function fixture() {
  const db = await mf.getD1Database("DB");
  for (const table of ["youtube_sync_uploads", "youtube_sync_upload_quota", "youtube_sync_broadcasts", "youtube_sync_dead", "youtube_sync_thumbnails", "youtube_sync_log", "youtube_sync_plan_items", "youtube_sync_plans", "youtube_sync_state", "youtube_sync_quota"]) await db.prepare(`DROP TABLE IF EXISTS ${table}`).run();
  const files = (await readdir(new URL("../migrations/", import.meta.url))).filter(name => name.endsWith(".sql")).sort();
  const sql = (await Promise.all(files.map(name => readFile(new URL(`../migrations/${name}`, import.meta.url), "utf8")))).join("\n").replace(/--.*$/gm, "");
  for (const statement of sql.split(";").map(s => s.trim()).filter(Boolean)) await db.prepare(statement.replace(/\s+/g, " ")).run();

  const google = { started: [] as Record<string, unknown>[], sent: [] as { offset: number; bytes: number }[], playlists: [] as string[], held: 0, expired: false, failNext: undefined as Error | undefined, stopAfter: undefined as number | undefined };
  const api: UploadApi = {
    async startUpload(input) { if (google.failNext) { const e = google.failNext; google.failNext = undefined; throw e; } google.started.push(input); google.held = 0; google.expired = false; return `https://www.googleapis.com/upload/youtube/v3/videos?upload_id=${google.started.length}`; },
    async uploadStatus(): Promise<UploadProgress> { return google.expired ? { state: "expired" } : google.held >= SIZE ? { state: "done", youtubeId: "abcdefghijk" } : { state: "partial", received: google.held }; },
    async uploadBytes(_uri, body, offset): Promise<UploadProgress> {
      const bytes = new Uint8Array(await new Response(body).arrayBuffer()).byteLength;
      google.sent.push({ offset, bytes });
      // A dropped connection part-way: Google keeps what arrived.
      if (google.stopAfter !== undefined) { google.held = offset + google.stopAfter; google.stopAfter = undefined; throw new TypeError("network connection lost"); }
      google.held = offset + bytes;
      return { state: "done", youtubeId: "abcdefghijk" };
    },
    async insertPlaylistItem(playlistId) { if (google.failNext) { const e = google.failNext; google.failNext = undefined; throw e; } google.playlists.push(playlistId); return "playlist-item-1"; },
  };
  const media = { missing: false, size: SIZE, get: async (_key: string, options?: { range?: { offset: number } }) => {
    if (media.missing) return null;
    const offset = options?.range?.offset ?? 0;
    return { size: media.size, body: new Response(new Uint8Array(media.size - offset)).body! };
  } };
  let clock = Date.parse("2026-11-30T18:00:00Z");
  const deps: UploadDeps = { db, store: new Store(db), api, media, now: () => new Date((clock += 1000)), dailyUploads: 3, categoryId: "28" };
  return { db, deps, google, media };
}

test("uploads an approved cut as Unlisted, adds it to the playlist, and counts one upload call", async () => {
  const f = await fixture();
  const result = await upload(f.deps, request());
  assert.deepEqual(result, { status: "uploaded", youtubeId: "abcdefghijk", playlistItemId: "playlist-item-1" });
  assert.deepEqual(f.google.started, [{ title: request().title, description: request().description, categoryId: "28", privacy: "unlisted", sizeBytes: SIZE, contentType: "video/mp4" }]);
  assert.deepEqual(f.google.sent, [{ offset: 0, bytes: SIZE }]);
  assert.deepEqual(f.google.playlists, ["PLLhUzhQuYhE0"]);
  const day = pacificDay(f.deps.now());
  assert.equal((await f.db.prepare("SELECT calls FROM youtube_sync_upload_quota WHERE day = ?1").bind(day).first<{ calls: number }>())?.calls, 1);
  assert.equal(await f.deps.store.quotaUsed(day), 50);
  assert.equal((await f.deps.store.lastLog())?.kind, "upload");
  assert.deepEqual(await uploadState(f.db, "review-datum-ep06-v3"), { requestId: "review-datum-ep06-v3", status: "done", youtubeId: "abcdefghijk", playlistItemId: "playlist-item-1", error: null });
});

test("is idempotent: the same request never uploads twice", async () => {
  const f = await fixture();
  await upload(f.deps, request());
  const again = await upload(f.deps, request());
  assert.deepEqual(again, { status: "uploaded", youtubeId: "abcdefghijk", playlistItemId: "playlist-item-1" });
  assert.equal(f.google.started.length, 1);
  assert.equal(f.google.playlists.length, 1);
  assert.deepEqual(await upload(f.deps, request({ sizeBytes: 999 })), { status: "failed", code: "request_conflict", message: "Request review-datum-ep06-v3 was made for a different source" });
});

test("resumes a dropped upload from the byte Google holds, in the same session", async () => {
  const f = await fixture();
  f.google.stopAfter = 400;
  await assert.rejects(upload(f.deps, request()), /network connection lost/);
  const result = await upload(f.deps, request());
  assert.equal(result.status, "uploaded");
  assert.equal(f.google.started.length, 1);
  assert.deepEqual(f.google.sent, [{ offset: 0, bytes: SIZE }, { offset: 400, bytes: SIZE - 400 }]);
});

test("says so when YouTube didn't make it Unlisted", async () => {
  const f = await fixture();
  f.deps.api.uploadBytes = async () => ({ state: "done", youtubeId: "abcdefghijk", privacy: "private" });
  const result = await upload(f.deps, request());
  assert.deepEqual(result, { status: "uploaded", youtubeId: "abcdefghijk", playlistItemId: "playlist-item-1", warning: "YouTube made it private, not unlisted: the API project may need YouTube's audit" });
  assert.deepEqual(await upload(f.deps, request()), result);
});

test("starts a new session when the old one expired", async () => {
  const f = await fixture();
  f.google.stopAfter = 10;
  await assert.rejects(upload(f.deps, request()));
  f.google.expired = true;
  assert.equal((await upload(f.deps, request())).status, "uploaded");
  assert.equal(f.google.started.length, 2);
});

test("waits for the quota reset instead of failing, for uploads and for the playlist", async () => {
  const f = await fixture();
  for (let i = 0; i < 3; i++) await f.db.prepare("INSERT INTO youtube_sync_upload_quota (day, calls) VALUES (?1, 1) ON CONFLICT(day) DO UPDATE SET calls = calls + 1").bind(pacificDay(f.deps.now())).run();
  const deferred = await upload(f.deps, request());
  assert.equal(deferred.status, "deferred");
  assert.ok(deferred.status === "deferred" && Date.parse(deferred.retryAt) > f.deps.now().getTime());
  assert.equal(f.google.started.length, 0);

  // YouTube's own refusal is a deferral too, and marks the bucket spent.
  const g = await fixture();
  g.google.failNext = new ServiceError("quota_exceeded", "quota", 502, 403);
  assert.equal((await upload(g.deps, request())).status, "deferred");
  assert.equal((await g.db.prepare("SELECT calls FROM youtube_sync_upload_quota").first<{ calls: number }>())?.calls, 3);

  // The video is up but the day's units are gone: only the playlist waits.
  const h = await fixture();
  await h.deps.store.spend(pacificDay(h.deps.now()), DAILY_BUDGET);
  assert.equal((await upload(h.deps, request())).status, "deferred");
  assert.equal(h.google.sent.length, 1);
  await h.db.prepare("DELETE FROM youtube_sync_quota").run();
  assert.deepEqual(await upload(h.deps, request()), { status: "uploaded", youtubeId: "abcdefghijk", playlistItemId: "playlist-item-1" });
  assert.equal(h.google.started.length, 1);
});

test("refuses what YouTube would refuse, and says what it can't fix", async () => {
  const f = await fixture();
  const bad = await upload(f.deps, request({ title: "A <b>title</b>" }));
  assert.equal(bad.status, "failed");
  assert.equal((await upload(f.deps, request({ sourceKey: "videos/x/stream.m3u8" }))).status, "failed");
  assert.equal((await upload(f.deps, request({ privacy: "secret" }))).status, "failed");
  f.media.missing = true;
  assert.deepEqual(await upload(f.deps, request()), { status: "failed", code: "source_missing", message: `The approved cut isn't at ${request().sourceKey}` });
  f.media.missing = false;
  f.media.size = 5;
  const g = await fixture();
  g.media.size = 5;
  assert.equal((await upload(g.deps, request())).status, "failed");
  // A 5xx is thrown for the caller to retry.
  const h = await fixture();
  h.google.failNext = new ServiceError("google_api_error", "videos.insert failed (HTTP 503)", 502, 503);
  await assert.rejects(upload(h.deps, request()), /HTTP 503/);
  assert.equal((await upload(h.deps, request())).status, "uploaded");
});

test("speaks YouTube's resumable upload protocol", async () => {
  const seen: { method?: string; url: string; headers: Headers }[] = [];
  let next: Response = new Response(null, { status: 200, headers: { location: "https://www.googleapis.com/upload/youtube/v3/videos?upload_id=xyz" } });
  const api = new GoogleClient({ clientId: "c", clientSecret: "s", refreshToken: "r" }, `UC${"a".repeat(22)}`, (async (input: RequestInfo | URL, init?: RequestInit) => {
    if (new URL(String(input)).hostname === "oauth2.googleapis.com") return Response.json({ access_token: "access" });
    seen.push({ method: init?.method, url: String(input), headers: new Headers(init?.headers) });
    return next;
  }) as typeof fetch);
  const uri = await api.startUpload({ title: "T", description: "D", categoryId: "28", privacy: "unlisted", sizeBytes: 1000, contentType: "video/mp4" });
  assert.equal(uri, "https://www.googleapis.com/upload/youtube/v3/videos?upload_id=xyz");
  const start = new URL(seen[0].url);
  assert.equal(start.searchParams.get("uploadType"), "resumable");
  assert.equal(start.searchParams.get("part"), "snippet,status");
  assert.equal(seen[0].headers.get("x-upload-content-length"), "1000");

  next = new Response(null, { status: 308, headers: { range: "bytes=0-399" } });
  assert.deepEqual(await api.uploadStatus(uri, 1000), { state: "partial", received: 400 });
  assert.equal(seen[1].headers.get("content-range"), "bytes */1000");
  next = new Response(null, { status: 308 });
  assert.deepEqual(await api.uploadStatus(uri, 1000), { state: "partial", received: 0 });
  next = new Response(null, { status: 404 });
  assert.deepEqual(await api.uploadStatus(uri, 1000), { state: "expired" });

  next = Response.json({ id: "abcdefghijk", status: { uploadStatus: "uploaded", privacyStatus: "unlisted" } }, { status: 201 });
  assert.deepEqual(await api.uploadBytes(uri, new Response(new Uint8Array(600)).body!, 400, 1000, "video/mp4"), { state: "done", youtubeId: "abcdefghijk", privacy: "unlisted" });
  assert.equal(seen.at(-1)!.headers.get("content-range"), "bytes 400-999/1000");
  assert.equal(seen.at(-1)!.headers.get("content-length"), "600");

  next = Response.json({ error: { errors: [{ reason: "uploadLimitExceeded" }] } }, { status: 403 });
  await assert.rejects(api.startUpload({ title: "T", description: "D", categoryId: "28", privacy: "unlisted", sizeBytes: 1000, contentType: "video/mp4" }), (error: unknown) => error instanceof ServiceError && error.code === "quota_exceeded");
  next = new Response(null, { status: 200, headers: { location: "https://evil.example/upload" } });
  await assert.rejects(api.startUpload({ title: "T", description: "D", categoryId: "28", privacy: "unlisted", sizeBytes: 1000, contentType: "video/mp4" }), /no upload session/);
});
