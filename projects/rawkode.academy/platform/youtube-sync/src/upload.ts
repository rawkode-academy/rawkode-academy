import { z } from "zod";
import { isQuota, ServiceError } from "./domain.ts";
import type { GoogleClient, UploadProgress } from "./google.ts";
import { secondsUntilReset } from "./queue.ts";
import { pacificDay, type Store } from "./store.ts";
import { DAILY_BUDGET } from "./sync.ts";

// Uploads an approved review cut to the channel (videos.insert), for
// collaboration-publisher. This Worker stays the only thing that writes to
// YouTube. Each request is a row keyed by its id, so a retry resumes the same
// resumable session from the byte Google last received, and a finished upload
// is never repeated.
//
// The video is not mapped in video-channels here: its Academy video isn't
// released yet, and video-channels is public. Until it is mapped, the daily
// plan never sees it, so nothing here fights the metadata sync.

export const CUT_CONTENT_TYPE = "video/mp4";
// Above this, YouTube refuses the file anyway.
const MAX_BYTES = 256 * 1024 ** 3;
export const PLAYLIST_ITEM_UNITS = 50;

const angles = (value: string) => !/[<>]/.test(value);
export const uploadRequest = z
  .object({
    requestId: z.string().regex(/^[A-Za-z0-9._:-]{1,128}$/),
    // The Academy video the upload is for.
    videoId: z.string().regex(/^[A-Za-z0-9-]{1,128}$/),
    // The approved cut, copied out of the drafts bucket into the content bucket.
    sourceKey: z.string().regex(/^studio\/recordings\/[A-Za-z0-9._-]+\/[A-Za-z0-9._-]+\/[A-Za-z0-9._-]+\.mp4$/),
    sizeBytes: z.number().int().positive().max(MAX_BYTES),
    title: z.string().trim().min(1).max(100).refine(angles, "No < or > in a YouTube title"),
    description: z.string().refine(value => new TextEncoder().encode(value).byteLength <= 5000, "Over 5,000 bytes").refine(angles, "No < or > in a YouTube description"),
    // Unlisted unless someone deliberately asks for otherwise.
    privacy: z.enum(["unlisted", "private", "public"]).default("unlisted"),
    playlistId: z.string().regex(/^[A-Za-z0-9_-]{10,64}$/).nullish(),
  })
  .strict();
export type UploadRequest = z.input<typeof uploadRequest>;

export type UploadResult =
  // warning: YouTube didn't set the privacy asked for (an unaudited API project gets private uploads).
  | { status: "uploaded"; youtubeId: string; playlistItemId: string | null; warning?: string }
  | { status: "deferred"; retryAt: string; reason: string }
  | { status: "failed"; code: string; message: string };

type Row = {
  request_id: string; academy_video_id: string; source_key: string; size_bytes: number; title: string; description: string; privacy: string;
  playlist_id: string | null; status: string; session_uri: string | null; youtube_id: string | null; playlist_item_id: string | null; error: string | null;
};

export type Media = { get(key: string, options?: { range?: { offset: number } }): Promise<{ body: ReadableStream; size: number } | null> };
export type UploadApi = Pick<GoogleClient, "startUpload" | "uploadStatus" | "uploadBytes" | "insertPlaylistItem">;
export type UploadDeps = {
  db: D1Database;
  store: Store;
  api: UploadApi;
  media: Media;
  now: () => Date;
  // videos.insert calls allowed per Pacific day (the bucket's default limit is 100).
  dailyUploads: number;
  categoryId: string;
};

const deferUntilReset = (now: Date, reason: string): UploadResult => ({ status: "deferred", retryAt: new Date(now.getTime() + secondsUntilReset(now) * 1000).toISOString(), reason });

export class UploadStore {
  constructor(private db: D1Database) {}
  get(requestId: string) {
    return this.db.prepare("SELECT * FROM youtube_sync_uploads WHERE request_id = ?1").bind(requestId).first<Row>();
  }
  async create(input: z.output<typeof uploadRequest>, at: string) {
    await this.db.prepare(`INSERT INTO youtube_sync_uploads (request_id, academy_video_id, source_key, size_bytes, title, description, privacy, playlist_id, status, created_at, updated_at)
      VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'pending', ?9, ?9) ON CONFLICT(request_id) DO NOTHING`)
      .bind(input.requestId, input.videoId, input.sourceKey, input.sizeBytes, input.title, input.description, input.privacy, input.playlistId ?? null, at).run();
  }
  async set(requestId: string, fields: Partial<Pick<Row, "status" | "session_uri" | "youtube_id" | "playlist_item_id" | "error">>, at: string) {
    const names = Object.keys(fields) as (keyof typeof fields)[];
    await this.db.prepare(`UPDATE youtube_sync_uploads SET ${names.map((name, i) => `${name} = ?${i + 3}`).join(", ")}, updated_at = ?2 WHERE request_id = ?1`)
      .bind(requestId, at, ...names.map(name => fields[name] ?? null)).run();
  }
  async uploadsOn(day: string) {
    return (await this.db.prepare("SELECT calls FROM youtube_sync_upload_quota WHERE day = ?1").bind(day).first<{ calls: number }>())?.calls ?? 0;
  }
  async countUpload(day: string) {
    await this.db.prepare("INSERT INTO youtube_sync_upload_quota (day, calls) VALUES (?1, 1) ON CONFLICT(day) DO UPDATE SET calls = calls + 1").bind(day).run();
  }
  async exhaustUploads(day: string, limit: number) {
    await this.db.prepare("INSERT INTO youtube_sync_upload_quota (day, calls) VALUES (?1, ?2) ON CONFLICT(day) DO UPDATE SET calls = MAX(calls, ?2)").bind(day, limit).run();
  }
}

// Gets the bytes to Google from `offset`, resuming a session if one exists.
async function sendBytes(deps: UploadDeps, row: Row, sessionUri: string, offset: number): Promise<UploadProgress> {
  const object = await deps.media.get(row.source_key, offset > 0 ? { range: { offset } } : undefined);
  if (!object) throw new ServiceError("source_missing", `The approved cut isn't at ${row.source_key}`, 404);
  if (offset === 0 && object.size !== row.size_bytes) throw new ServiceError("source_changed", `The cut at ${row.source_key} is ${object.size} bytes, not ${row.size_bytes}`, 409);
  return deps.api.uploadBytes(sessionUri, object.body, offset, row.size_bytes, CUT_CONTENT_TYPE);
}

export async function upload(deps: UploadDeps, raw: unknown): Promise<UploadResult> {
  const parsed = uploadRequest.safeParse(raw);
  if (!parsed.success) return { status: "failed", code: "invalid_input", message: parsed.error.issues.map(i => `${i.path.join(".")}: ${i.message}`).join("; ") };
  const input = parsed.data;
  const uploads = new UploadStore(deps.db);
  const at = () => deps.now().toISOString();
  await uploads.create(input, at());
  let row = (await uploads.get(input.requestId))!;
  if (row.source_key !== input.sourceKey || row.size_bytes !== input.sizeBytes || row.academy_video_id !== input.videoId) {
    return { status: "failed", code: "request_conflict", message: `Request ${input.requestId} was made for a different source` };
  }
  const done = (youtubeId: string, playlistItemId: string | null, warning: string | null): UploadResult => ({ status: "uploaded", youtubeId, playlistItemId, ...(warning ? { warning } : {}) });
  if (row.status === "done" && row.youtube_id) return done(row.youtube_id, row.playlist_item_id, row.error);

  try {
    // 1. The video: resume the session if there is one, else start one (1 upload call).
    while (!row.youtube_id) {
      let progress: UploadProgress | null = row.session_uri ? await deps.api.uploadStatus(row.session_uri, row.size_bytes) : null;
      if (progress?.state === "expired") {
        await uploads.set(row.request_id, { session_uri: null, status: "pending" }, at());
        row = { ...row, session_uri: null };
        progress = null;
      }
      if (!row.session_uri) {
        const day = pacificDay(deps.now());
        if ((await uploads.uploadsOn(day)) >= deps.dailyUploads) return deferUntilReset(deps.now(), "today's video uploads are used up");
        const sessionUri = await deps.api.startUpload({ title: row.title, description: row.description, categoryId: deps.categoryId, privacy: row.privacy as "unlisted", sizeBytes: row.size_bytes, contentType: CUT_CONTENT_TYPE });
        await uploads.countUpload(day);
        await uploads.set(row.request_id, { session_uri: sessionUri, status: "uploading" }, at());
        row = { ...row, session_uri: sessionUri, status: "uploading" };
        progress = { state: "partial", received: 0 };
      }
      if (progress?.state === "partial") progress = await sendBytes(deps, row, row.session_uri!, progress.received);
      if (progress?.state === "done") {
        const warning = progress.privacy && progress.privacy !== row.privacy ? `YouTube made it ${progress.privacy}, not ${row.privacy}: the API project may need YouTube's audit` : null;
        await uploads.set(row.request_id, { youtube_id: progress.youtubeId, session_uri: null, status: "uploaded", error: warning }, at());
        row = { ...row, youtube_id: progress.youtubeId, session_uri: null, status: "uploaded", error: warning };
        await deps.store.log({ planId: `upload:${row.request_id}`, youtubeId: progress.youtubeId, at: at(), kind: "upload", result: "ok", detail: `${row.privacy} upload of ${row.academy_video_id}`, before: null, after: null });
      } else if (progress?.state === "partial") {
        // Google holds part of it; the caller retries and the next attempt resumes from there.
        throw new ServiceError("upload_incomplete", `Google has ${progress.received} of ${row.size_bytes} bytes`, 503, 503);
      }
    }

    const youtubeId = row.youtube_id;
    // 2. The playlist (50 units from the daily 10,000).
    if (row.playlist_id && !row.playlist_item_id) {
      const day = pacificDay(deps.now());
      if ((await deps.store.quotaUsed(day)) + PLAYLIST_ITEM_UNITS > DAILY_BUDGET) return deferUntilReset(deps.now(), "today's quota is used up");
      const item = await deps.api.insertPlaylistItem(row.playlist_id, youtubeId);
      await deps.store.spend(day, PLAYLIST_ITEM_UNITS);
      await uploads.set(row.request_id, { playlist_item_id: item }, at());
      row = { ...row, playlist_item_id: item };
    }
    await uploads.set(row.request_id, { status: "done" }, at());
    return done(youtubeId, row.playlist_item_id, row.error);
  } catch (error) {
    if (isQuota(error)) {
      const day = pacificDay(deps.now());
      // Before the video exists it is the upload bucket that ran out; after, the units.
      if (!row.youtube_id) await uploads.exhaustUploads(day, deps.dailyUploads);
      else await deps.store.exhaust(day, DAILY_BUDGET + 1);
      return deferUntilReset(deps.now(), "YouTube says the quota is used up");
    }
    if (error instanceof ServiceError && !(error.upstreamStatus !== undefined && (error.upstreamStatus >= 500 || error.upstreamStatus === 408 || error.upstreamStatus === 429))) {
      await uploads.set(row.request_id, { status: "failed", error: `${error.code}: ${error.message}` }, at());
      return { status: "failed", code: error.code, message: error.message };
    }
    // Network trouble, a timeout or a 5xx: the caller retries and this resumes.
    throw error;
  }
}

export async function uploadState(db: D1Database, requestId: string) {
  const row = await new UploadStore(db).get(requestId);
  return row ? { requestId: row.request_id, status: row.status, youtubeId: row.youtube_id, playlistItemId: row.playlist_item_id, error: row.error } : null;
}
