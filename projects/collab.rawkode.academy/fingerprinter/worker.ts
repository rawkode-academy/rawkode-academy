import { DurableObject } from "cloudflare:workers";
import dispatcher, { type Env, type FingerprinterStub } from "./dispatch.ts";

// The Worker entry point: the queue consumer (dispatch.ts) and the Durable
// Object that owns the fingerprint container. Kept apart from dispatch.ts so
// that file runs in plain Node tests.

export class Fingerprinter extends DurableObject<Env> implements FingerprinterStub {
	/** Runs the container once and returns when it exits. A run already in flight is waited on, not repeated. */
	async fingerprint(urls: { source: string; target?: string; audioTarget?: string }): Promise<void> {
		const container = this.ctx.container;
		if (!container) throw new Error("No container is configured for this Durable Object");
		if (!container.running) {
			container.start({
				env: {
					FINGERPRINT_SOURCE_URL: urls.source,
					...(urls.target ? { FINGERPRINT_TARGET_URL: urls.target } : {}),
					...(urls.audioTarget ? { FINGERPRINT_AUDIO_TARGET_URL: urls.audioTarget } : {}),
				},
				// The container reads the cut and writes the fingerprint over signed R2 URLs.
				enableInternet: true,
			});
		}
		await container.monitor();
	}
}

export default dispatcher;
