import { type DraftsEnv, fingerprintKey, FINGERPRINT_CONTENT_TYPE, readUrl, uploadUrl } from "../src/lib/drafts.ts";

// Starts the fingerprint job for every cut that lands in the drafts bucket.
// R2 tells the queue about each new object (reviews/<review>/v<N>.mp4); this
// consumer signs a read URL for the cut and a write URL for its fingerprint and
// runs the Cloud Run job, `collab-fingerprint-job`, with both. Same shape as
// studio-recording-ingest and its transcoding job.

export interface Env extends DraftsEnv {
	DRAFTS: R2Bucket;
	/** Secrets Store secret: the Google service account that may run the job. */
	GCP_SERVICE_ACCOUNT_JSON: { get(): Promise<string> };
	GCP_PROJECT_ID: string;
	GCP_REGION: string;
	GCP_FINGERPRINT_JOB: string;
}

/** How long the job's two signed URLs work: queueing, a long encode and the upload fit in this. */
export const JOB_URL_SECONDS = 3 * 60 * 60;

const CUT = /^reviews\/([A-Za-z0-9][A-Za-z0-9-]{0,127})\/v([1-9][0-9]*)\.mp4$/;

/** The cut an R2 event notification is about, or null for anything else in the bucket. */
export const cutFromNotification = (body: unknown): { reviewId: string; version: number; key: string } | null => {
	const event = body as { action?: unknown; object?: { key?: unknown } } | null;
	const key = event?.object?.key;
	if (typeof key !== "string") return null;
	const action = String(event?.action ?? "");
	// Only creations: PutObject, CopyObject, CompleteMultipartUpload. A delete must not start a job.
	if (!/^(PutObject|CopyObject|CompleteMultipartUpload)$/.test(action)) return null;
	const match = CUT.exec(key);
	return match ? { reviewId: match[1]!, version: Number(match[2]), key } : null;
};

interface ServiceAccount {
	client_email: string;
	private_key: string;
	token_uri?: string;
}

const base64Url = (input: ArrayBuffer | string) => {
	const bytes = typeof input === "string" ? new TextEncoder().encode(input) : new Uint8Array(input);
	let binary = "";
	for (const byte of bytes) binary += String.fromCharCode(byte);
	return btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
};

/** An OAuth access token for the service account, by the JWT bearer grant. */
export const googleAccessToken = async (account: ServiceAccount, request: typeof fetch = fetch, now = Date.now()): Promise<string> => {
	const issued = Math.floor(now / 1000);
	const audience = account.token_uri ?? "https://oauth2.googleapis.com/token";
	const unsigned = `${base64Url(JSON.stringify({ alg: "RS256", typ: "JWT" }))}.${base64Url(
		JSON.stringify({ iss: account.client_email, scope: "https://www.googleapis.com/auth/cloud-platform", aud: audience, iat: issued, exp: issued + 3600 }),
	)}`;
	const pem = account.private_key.replace(/-----(BEGIN|END) PRIVATE KEY-----/g, "").replace(/\s+/g, "");
	const key = await crypto.subtle.importKey("pkcs8", Uint8Array.from(atob(pem), (c) => c.charCodeAt(0)), { name: "RSASSA-PKCS1-v1_5", hash: "SHA-256" }, false, ["sign"]);
	const signature = await crypto.subtle.sign("RSASSA-PKCS1-v1_5", key, new TextEncoder().encode(unsigned));
	const response = await request(audience, {
		method: "POST",
		headers: { "Content-Type": "application/x-www-form-urlencoded" },
		body: new URLSearchParams({ grant_type: "urn:ietf:params:oauth:grant-type:jwt-bearer", assertion: `${unsigned}.${base64Url(signature)}` }),
	});
	if (!response.ok) throw new Error(`Google token exchange failed: ${response.status} ${(await response.text()).slice(0, 200)}`);
	const token = (await response.json()) as { access_token?: string };
	if (!token.access_token) throw new Error("Google token exchange returned no access_token");
	return token.access_token;
};

/** Runs the job for one cut. Skips a cut that already has a fingerprint. Returns what it did. */
export const dispatchCut = async (env: Env, cut: { key: string; reviewId: string; version: number }, request: typeof fetch = fetch): Promise<"started" | "skipped"> => {
	const target = fingerprintKey(cut.reviewId, cut.version);
	if (await env.DRAFTS.head(target)) return "skipped";
	const source = await readUrl(env, cut.key, JOB_URL_SECONDS);
	const store = await uploadUrl(env, target, new Date(), FINGERPRINT_CONTENT_TYPE, JOB_URL_SECONDS);
	const account = JSON.parse(await env.GCP_SERVICE_ACCOUNT_JSON.get()) as ServiceAccount;
	const token = await googleAccessToken(account, request);
	const job = `projects/${env.GCP_PROJECT_ID}/locations/${env.GCP_REGION}/jobs/${env.GCP_FINGERPRINT_JOB}`;
	const response = await request(`https://run.googleapis.com/v2/${job}:run`, {
		method: "POST",
		headers: { Authorization: `Bearer ${token}`, "Content-Type": "application/json" },
		body: JSON.stringify({
			overrides: {
				containerOverrides: [
					{
						env: [
							{ name: "FINGERPRINT_SOURCE_URL", value: source.url },
							{ name: "FINGERPRINT_TARGET_URL", value: store.url },
						],
					},
				],
			},
		}),
	});
	if (!response.ok) throw new Error(`Cloud Run jobs.run failed: ${response.status} ${(await response.text()).slice(0, 300)}`);
	return "started";
};

export default {
	async queue(batch: MessageBatch<unknown>, env: Env): Promise<void> {
		for (const message of batch.messages) {
			const cut = cutFromNotification(message.body);
			if (!cut) {
				message.ack();
				continue;
			}
			try {
				console.log(`${cut.key}: ${await dispatchCut(env, cut)}`);
				message.ack();
			} catch (error) {
				console.error(`${cut.key}: ${error instanceof Error ? error.message : error}`);
				message.retry({ delaySeconds: 120 });
			}
		}
	},
} satisfies ExportedHandler<Env>;
