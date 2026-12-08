import { presign } from "./presign.ts";

// Draft cuts live in a private R2 bucket with no public access, no r2.dev URL
// and no custom domain. The portal checks who may see a cut, then hands the
// browser a URL signed for that one object that lapses in minutes. Reads and
// writes use separate R2 API tokens scoped to the bucket, held as secrets.

export interface DraftsEnv {
	R2_ACCOUNT_ID: string;
	DRAFTS_BUCKET: string;
	DRAFTS_READ_ACCESS_KEY_ID?: string;
	DRAFTS_READ_SECRET_ACCESS_KEY?: string;
	DRAFTS_WRITE_ACCESS_KEY_ID?: string;
	DRAFTS_WRITE_SECRET_ACCESS_KEY?: string;
}

/** How long a playback URL works. The player asks for a new one before then. */
export const PLAY_SECONDS = 300;
/** An upload must start within this; it may take longer to finish. */
export const UPLOAD_SECONDS = 900;
export const CUT_CONTENT_TYPE = "video/mp4";
/** R2's limit for one PUT. */
export const MAX_CUT_BYTES = 5 * 1024 ** 3;

export class DraftsNotConfigured extends Error {
	constructor() {
		super("Draft storage isn't set up yet: the drafts bucket credentials are missing");
	}
}

const SAFE_ID = /^[a-z0-9][a-z0-9-]{0,127}$/i;

/** Where a cut lives: reviews/<reviewId>/v<version>.mp4. */
export const draftKey = (reviewId: string, version: number) => {
	if (!SAFE_ID.test(reviewId)) throw new Error("Invalid review id");
	if (!Number.isInteger(version) || version < 1) throw new Error("Invalid cut");
	return `reviews/${reviewId}/v${version}.mp4`;
};

/** A cut's sound fingerprint (see audio-fingerprint.ts): reviews/<reviewId>/v<version>.afp. */
export const audioFingerprintKey = (reviewId: string, version: number) => draftKey(reviewId, version).replace(/\.mp4$/, ".afp");

/** A cut's fingerprint (see fingerprint.ts), beside the cut: reviews/<reviewId>/v<version>.fp. */
export const fingerprintKey = (reviewId: string, version: number) => draftKey(reviewId, version).replace(/\.mp4$/, ".fp");

export const FINGERPRINT_CONTENT_TYPE = "application/octet-stream";

/** A new review is keyed by its video id: a video has one review. */
export const reviewIdFor = (videoId: string) => {
	if (!SAFE_ID.test(videoId)) throw new Error("Video ids may only contain letters, digits and dashes");
	return videoId;
};

const credentials = (env: DraftsEnv, access: "read" | "write") => {
	const id = access === "read" ? env.DRAFTS_READ_ACCESS_KEY_ID : env.DRAFTS_WRITE_ACCESS_KEY_ID;
	const secret = access === "read" ? env.DRAFTS_READ_SECRET_ACCESS_KEY : env.DRAFTS_WRITE_SECRET_ACCESS_KEY;
	if (!id || !secret || !env.R2_ACCOUNT_ID || !env.DRAFTS_BUCKET) throw new DraftsNotConfigured();
	return { accessKeyId: id, secretAccessKey: secret };
};

const sign = (env: DraftsEnv, access: "read" | "write", method: "GET" | "PUT" | "HEAD", key: string, seconds: number, now: Date, signedHeaders?: Record<string, string>) =>
	presign({
		method,
		host: `${env.R2_ACCOUNT_ID}.r2.cloudflarestorage.com`,
		path: `/${env.DRAFTS_BUCKET}/${key}`,
		region: "auto",
		...credentials(env, access),
		expiresInSeconds: seconds,
		now,
		signedHeaders,
	});

export interface SignedUrl {
	url: string;
	expiresAt: string;
}

/** A read-only URL for one cut, for the player. */
export const playUrl = async (env: DraftsEnv, key: string, now = new Date()): Promise<SignedUrl> => ({
	url: await sign(env, "read", "GET", key, PLAY_SECONDS, now),
	expiresAt: new Date(now.getTime() + PLAY_SECONDS * 1000).toISOString(),
});

/** A write URL for one object's key. The upload must send the Content-Type it was signed for (video/mp4 for a cut). */
export const uploadUrl = async (env: DraftsEnv, key: string, now = new Date(), contentType = CUT_CONTENT_TYPE, seconds = UPLOAD_SECONDS): Promise<SignedUrl & { headers: Record<string, string> }> => ({
	url: await sign(env, "write", "PUT", key, seconds, now, { "content-type": contentType }),
	expiresAt: new Date(now.getTime() + seconds * 1000).toISOString(),
	headers: { "Content-Type": contentType },
});

/** A read URL that outlives the player's, for a job that streams a whole cut. */
export const readUrl = async (env: DraftsEnv, key: string, seconds: number, now = new Date()): Promise<SignedUrl> => ({
	url: await sign(env, "read", "GET", key, seconds, now),
	expiresAt: new Date(now.getTime() + seconds * 1000).toISOString(),
});

/** A cut's fingerprint bytes, or null when the cut has none (delivered before fingerprints, or undecodable in the browser). */
export const readFingerprint = async (env: DraftsEnv, key: string, fetcher: typeof fetch = fetch): Promise<Uint8Array | null> => {
	const response = await fetcher(await sign(env, "read", "GET", key, 60, new Date()));
	if (response.status === 404) return null;
	if (!response.ok) throw new Error(`The drafts bucket answered ${response.status}`);
	return new Uint8Array(await response.arrayBuffer());
};

/** Whether a cut was uploaded, and its size. */
export const headDraft = async (env: DraftsEnv, key: string, fetcher: typeof fetch = fetch): Promise<{ size: number; contentType: string | null } | null> => {
	const url = await sign(env, "read", "HEAD", key, 60, new Date());
	const response = await fetcher(url, { method: "HEAD" });
	if (response.status === 404) return null;
	if (!response.ok) throw new Error(`The drafts bucket answered ${response.status}`);
	return { size: Number(response.headers.get("content-length") ?? 0), contentType: response.headers.get("content-type") };
};
