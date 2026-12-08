import { type DraftsEnv, audioFingerprintKey, fingerprintKey, FINGERPRINT_CONTENT_TYPE, readUrl, uploadUrl } from "../src/lib/drafts.ts";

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
	/** `target` is the picture fingerprint to store, `audioTarget` the sound one; each only when missing. */
	fingerprint(urls: { source: string; target?: string; audioTarget?: string }): Promise<void>;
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

/** Runs the container for one cut and checks it stored what was missing. Skips a cut that has both fingerprints. Returns what it did. */
export const dispatchCut = async (env: Env, cut: { key: string; reviewId: string; version: number }): Promise<"fingerprinted" | "skipped"> => {
	const pictureKey = fingerprintKey(cut.reviewId, cut.version);
	const soundKey = audioFingerprintKey(cut.reviewId, cut.version);
	const [hasPicture, hasSound] = await Promise.all([env.DRAFTS.head(pictureKey), env.DRAFTS.head(soundKey)]);
	if (hasPicture && hasSound) return "skipped";
	const source = await readUrl(env, cut.key, JOB_URL_SECONDS);
	const sign = async (key: string) => (await uploadUrl(env, key, new Date(), FINGERPRINT_CONTENT_TYPE, JOB_URL_SECONDS)).url;
	// One Durable Object per cut: a redelivered message waits on the run in flight instead of starting a second container.
	await env.FINGERPRINTER.get(env.FINGERPRINTER.idFromName(cut.key)).fingerprint({
		source: source.url,
		...(hasPicture ? {} : { target: await sign(pictureKey) }),
		...(hasSound ? {} : { audioTarget: await sign(soundKey) }),
	});
	// The container exits when it is done whether or not it stored anything, so the fingerprints are the proof.
	const [picture, sound] = await Promise.all([hasPicture ? true : env.DRAFTS.head(pictureKey), hasSound ? true : env.DRAFTS.head(soundKey)]);
	if (!picture) throw new Error("the container exited without storing the picture fingerprint");
	if (!sound) throw new Error("the container exited without storing the sound fingerprint");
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
