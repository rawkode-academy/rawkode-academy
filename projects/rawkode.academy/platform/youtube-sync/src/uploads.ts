import { WorkerEntrypoint } from "cloudflare:workers";
import { GoogleClient } from "./google.ts";
import { Store } from "./store.ts";
import { upload, uploadState, type UploadResult } from "./upload.ts";

// Uploads of approved review cuts, for collaboration-publisher through a
// service binding (no public route). Each call either finishes the upload,
// says when to try again (quota), or says why it can't; a network failure or
// a 5xx throws, and a retry resumes where it stopped.
export class Uploads extends WorkerEntrypoint<CloudflareEnv> {
  async upload(input: unknown): Promise<UploadResult> {
    const api = new GoogleClient({ clientId: this.env.YOUTUBE_SYNC_CLIENT_ID, clientSecret: this.env.YOUTUBE_SYNC_CLIENT_SECRET, refreshToken: this.env.YOUTUBE_SYNC_REFRESH_TOKEN }, this.env.YOUTUBE_CHANNEL_ID);
    return upload({
      db: this.env.DB,
      store: new Store(this.env.DB),
      api,
      media: this.env.MEDIA,
      now: () => new Date(),
      dailyUploads: Number(this.env.UPLOAD_DAILY_LIMIT) || 90,
      categoryId: this.env.UPLOAD_CATEGORY_ID || "28",
    }, input);
  }

  async status(requestId: string) {
    return uploadState(this.env.DB, String(requestId));
  }
}
