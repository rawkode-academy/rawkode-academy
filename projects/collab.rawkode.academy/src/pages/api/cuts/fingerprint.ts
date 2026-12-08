import type { APIRoute } from "astro";
import { env } from "cloudflare:workers";
import { FINGERPRINT_CONTENT_TYPE, fingerprintKey, uploadUrl } from "../../../lib/drafts.ts";
import { gql } from "../../../lib/gateway.ts";
import { REVIEW_CUTS, type ReviewCutsData } from "../../../lib/queries.ts";
import { badRequest, failure, forbidden } from "../../../lib/respond.ts";
import { scopeFor } from "../../../lib/scope.ts";

/**
 * Staff asked to fingerprint a cut that was delivered without one (before
 * fingerprints existed, or from a browser that couldn't decode it). The
 * browser streams the cut from the drafts bucket, works the fingerprint out,
 * and uploads it to the URL this returns: signed to write exactly that
 * object, for a few minutes.
 */
export const POST: APIRoute = async ({ request, locals }) => {
	const session = locals.session!;
	const scope = scopeFor(session);
	if (!scope.canTriage || scope.readOnly) return forbidden();
	const input = (await request.json().catch(() => null)) as { reviewId?: unknown; version?: unknown } | null;
	const reviewId = typeof input?.reviewId === "string" ? input.reviewId : "";
	const version = Number(input?.version);
	try {
		const { review } = await gql<ReviewCutsData>(env, session.accessToken, REVIEW_CUTS, { id: reviewId });
		const cut = review?.versions.find((v) => v.version === version);
		if (!review || !cut?.storageKey) return badRequest("That cut isn't stored in the drafts bucket");
		const target = await uploadUrl(env, fingerprintKey(reviewId, version), new Date(), FINGERPRINT_CONTENT_TYPE);
		return Response.json({ url: target.url, headers: target.headers });
	} catch (error) {
		return failure(error);
	}
};
