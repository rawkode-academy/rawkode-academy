// Worker secrets, uploaded by the deploy task from Infisical
// (/projects/collab-rawkode-academy, written by infrastructure/review-drafts). They are
// R2 S3 credentials scoped to the private drafts bucket: one read-only for
// playback, one that can write for uploads. Optional until they exist.
declare namespace Cloudflare {
	interface Env {
		DRAFTS_READ_ACCESS_KEY_ID?: string;
		DRAFTS_READ_SECRET_ACCESS_KEY?: string;
		DRAFTS_WRITE_ACCESS_KEY_ID?: string;
		DRAFTS_WRITE_SECRET_ACCESS_KEY?: string;
	}
}
