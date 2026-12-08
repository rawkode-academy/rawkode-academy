import { type DraftsEnv, fingerprintKey, FINGERPRINT_CONTENT_TYPE, readUrl, uploadUrl } from "../src/lib/drafts.ts";

// Starts the fingerprint container for every cut that lands in the drafts
// bucket. R2 tells the queue about each new object (reviews/<review>/v<N>.mp4);
// this consumer signs a read URL for the cut and a write URL for its
// fingerprint and runs a Cloudflare Container (worker.ts) with both.

export interface Env extends DraftsEnv {
	DRAFTS: R2Bucket;
	/** One Durable Object per cut, each running one container (see worker.ts). */
	FINGERPRINTER: DurableObjectNamespace<FingerprinterStub>;
}

/** What the dispatcher needs from the Durable Object that owns the container. */
export interface FingerprinterStub extends Rpc.DurableObjectBranded {
	fingerprint(urls: { source: string; target: string }): Promise<void>;
}

/** How long the container's two signed URLs work: queueing, a long encode and the upload fit in this. */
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

/** Runs the container for one cut and checks it stored the fingerprint. Skips a cut that already has one. Returns what it did. */
export const dispatchCut = async (env: Env, cut: { key: string; reviewId: string; version: number }): Promise<"fingerprinted" | "skipped"> => {
	const target = fingerprintKey(cut.reviewId, cut.version);
	if (await env.DRAFTS.head(target)) return "skipped";
	const source = await readUrl(env, cut.key, JOB_URL_SECONDS);
	const store = await uploadUrl(env, target, new Date(), FINGERPRINT_CONTENT_TYPE, JOB_URL_SECONDS);
	// One Durable Object per cut: a redelivered message waits on the run in flight instead of starting a second container.
	await env.FINGERPRINTER.get(env.FINGERPRINTER.idFromName(cut.key)).fingerprint({ source: source.url, target: store.url });
	// The container exits when it is done whether or not it stored anything, so the fingerprint is the proof.
	if (!(await env.DRAFTS.head(target))) throw new Error("the container exited without storing a fingerprint");
	return "fingerprinted";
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
