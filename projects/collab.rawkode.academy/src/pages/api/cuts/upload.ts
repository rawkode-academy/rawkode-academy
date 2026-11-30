import type { APIRoute } from "astro";
import { env } from "cloudflare:workers";
import { draftKey, reviewIdFor, uploadUrl } from "../../../lib/drafts.ts";
import { gql } from "../../../lib/gateway.ts";
import { REVIEW_CUTS, type ReviewCutsData } from "../../../lib/queries.ts";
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
	const input = (await request.json().catch(() => null)) as { reviewId?: unknown; collaboratorId?: unknown; videoId?: unknown } | null;
	try {
		let reviewId: string;
		try {
			reviewId = typeof input?.reviewId === "string" ? input.reviewId : reviewIdFor(String(input?.collaboratorId ?? ""), String(input?.videoId ?? ""));
		} catch (error) {
			return badRequest(error instanceof Error ? error.message : "Invalid video");
		}
		const { review } = await gql<ReviewCutsData>(env, session.accessToken, REVIEW_CUTS, { id: reviewId });
		if (typeof input?.reviewId === "string" && !review) return badRequest("Review not found");
		if (typeof input?.reviewId !== "string" && review) return badRequest(`A review for that video already exists: ${reviewId}`);
		if (review && !review.canDeliver) return badRequest("This review is closed: its cut was approved");
		const version = review ? review.draftVersion + 1 : 1;
		const key = draftKey(reviewId, version);
		return Response.json({ reviewId, version, key, ...(await uploadUrl(env, key)) });
	} catch (error) {
		return failure(error);
	}
};
