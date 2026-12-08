import type { APIRoute } from "astro";
import { env } from "cloudflare:workers";
import { FINGERPRINT_CONTENT_TYPE, draftKey, fingerprintKey, reviewIdFor, uploadUrl } from "../../../lib/drafts.ts";
import { gql } from "../../../lib/gateway.ts";
import { REVIEW_CUTS, REVIEW_VIDEOS, type ReviewCutsData, type ReviewVideosData } from "../../../lib/queries.ts";
import { badRequest, failure, forbidden } from "../../../lib/respond.ts";
import { scopeFor } from "../../../lib/scope.ts";

/**
 * Staff ask where to upload the next cut of a review (or the first cut of a
 * new one) and get a URL signed to write exactly that object, for a few
 * minutes. The file goes from the browser straight to the private drafts
 * bucket, never through the Worker.
 */
export const POST: APIRoute = async ({ request, locals }) => {
	const session = locals.session!;
	const scope = scopeFor(session);
	if (!scope.canTriage || scope.readOnly) return forbidden();
	const input = (await request.json().catch(() => null)) as { reviewId?: unknown; videoId?: unknown } | null;
	const opening = typeof input?.reviewId !== "string";
	try {
		let reviewId: string;
		try {
			reviewId = opening ? reviewIdFor(String(input?.videoId ?? "")) : String(input?.reviewId);
		} catch (error) {
			return badRequest(error instanceof Error ? error.message : "Invalid video");
		}
		if (opening) {
			const { reviews } = await gql<ReviewVideosData>(env, session.accessToken, REVIEW_VIDEOS);
			const existing = reviews.find((r) => r.videoId === reviewId);
			if (existing) return badRequest(`A review for that video already exists: ${existing.id}`);
		}
		const { review } = await gql<ReviewCutsData>(env, session.accessToken, REVIEW_CUTS, { id: reviewId });
		if (!opening && !review) return badRequest("Review not found");
		if (review && !review.canDeliver) return badRequest("This review is closed: its cut was approved");
		const version = review ? review.draftVersion + 1 : 1;
		const key = draftKey(reviewId, version);
		const fingerprint = await uploadUrl(env, fingerprintKey(reviewId, version), new Date(), FINGERPRINT_CONTENT_TYPE);
		return Response.json({ reviewId, version, key, ...(await uploadUrl(env, key)), fingerprint: { url: fingerprint.url, headers: fingerprint.headers } });
	} catch (error) {
		return failure(error);
	}
};
