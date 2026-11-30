import type { APIRoute } from "astro";
import { env } from "cloudflare:workers";
import { CUT_CONTENT_TYPE, MAX_CUT_BYTES, draftKey, headDraft } from "../../../lib/drafts.ts";
import { gql } from "../../../lib/gateway.ts";
import { DELIVER_CUT } from "../../../lib/queries.ts";
import { badRequest, failure, forbidden } from "../../../lib/respond.ts";
import { scopeFor } from "../../../lib/scope.ts";

interface DeliverInput {
	reviewId?: unknown;
	version?: unknown;
	notes?: unknown;
	durationMs?: unknown;
	newReview?: Record<string, unknown> | null;
}

const text = (value: unknown) => (typeof value === "string" && value.trim() !== "" ? value.trim() : undefined);

/**
 * Once the upload has finished, staff deliver it: the Worker checks the object
 * is in the drafts bucket, then records the cut. Delivering a cut clears both
 * sides' approvals and reopens the review.
 */
export const POST: APIRoute = async ({ request, locals }) => {
	const session = locals.session!;
	const scope = scopeFor(session);
	if (!scope.canTriage || scope.readOnly) return forbidden();
	const input = (await request.json().catch(() => null)) as DeliverInput | null;
	const reviewId = text(input?.reviewId);
	const version = Number(input?.version);
	if (!reviewId || !Number.isInteger(version) || version < 1) return badRequest("Give the review and cut");
	try {
		const key = draftKey(reviewId, version);
		const uploaded = await headDraft(env, key);
		if (!uploaded || uploaded.size === 0) return badRequest("The upload isn't in the drafts bucket yet");
		if (uploaded.size > MAX_CUT_BYTES) return badRequest("That file is over 5 GB");
		if (uploaded.contentType && uploaded.contentType !== CUT_CONTENT_TYPE) return badRequest("A cut must be an MP4");
		const fresh = input?.newReview;
		const durationMs = Number(input?.durationMs);
		const { deliverReviewCut } = await gql<{ deliverReviewCut: { id: string } }>(env, session.accessToken, DELIVER_CUT, {
			input: {
				reviewId,
				version,
				storageKey: key,
				sizeBytes: uploaded.size,
				durationMs: Number.isFinite(durationMs) && durationMs > 0 ? Math.round(durationMs) : null,
				notes: text(input?.notes) ?? null,
				newReview: fresh
					? {
							collaboratorId: text(fresh.collaboratorId),
							organizationId: text(fresh.organizationId),
							videoId: text(fresh.videoId),
							title: text(fresh.title),
							dueAt: text(fresh.dueAt) ?? null,
							youtubeTitle: text(fresh.youtubeTitle) ?? null,
							youtubeDescription: typeof fresh.youtubeDescription === "string" ? fresh.youtubeDescription : null,
							youtubePlaylistId: text(fresh.youtubePlaylistId) ?? null,
						}
					: null,
			},
		});
		return Response.json({ reviewId: deliverReviewCut.id, url: `/reviews/${deliverReviewCut.id}` });
	} catch (error) {
		return failure(error);
	}
};
