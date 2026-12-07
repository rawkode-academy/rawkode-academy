import type { APIRoute } from "astro";
import { env } from "cloudflare:workers";
import { gql } from "../../lib/gateway.ts";
import { ADD_COMMENT, APPROVE, RESOLVE, RETRY_PUBLICATION, SET_PUBLISHING, SIGN_OFF, TRIAGE } from "../../lib/queries.ts";
import { badRequest, failure, forbidden } from "../../lib/respond.ts";
import { scopeFor } from "../../lib/scope.ts";

/**
 * The review page's actions. Each is one mutation on the federated API, run as
 * the signed-in member; the subgraph decides whether they may.
 */
export const POST: APIRoute = async ({ request, locals }) => {
	const session = locals.session!;
	if (scopeFor(session).readOnly) return forbidden("Read-only while viewing as");
	const input = (await request.json().catch(() => null)) as Record<string, unknown> | null;
	const call = (query: string, variables: Record<string, unknown>) => gql(env, session.accessToken, query, variables);
	try {
		switch (input?.action) {
			case "comment":
				await call(ADD_COMMENT, {
					reviewId: String(input.reviewId),
					body: String(input.body ?? ""),
					timestampMs: typeof input.timestampMs === "number" ? Math.round(input.timestampMs) : null,
				});
				break;
			case "triage":
				await call(TRIAGE, { id: String(input.id), triage: String(input.triage) });
				break;
			case "resolve":
				await call(RESOLVE, { id: String(input.id), resolved: input.resolved === true });
				break;
			case "signoff":
				await call(SIGN_OFF, { id: String(input.reviewId) });
				break;
			case "approve":
				await call(APPROVE, { reviewId: String(input.reviewId), version: Number(input.version) });
				break;
			case "publishing":
				await call(SET_PUBLISHING, {
					reviewId: String(input.reviewId),
					youtubeTitle: String(input.youtubeTitle ?? ""),
					youtubeDescription: String(input.youtubeDescription ?? ""),
					youtubePlaylistId: typeof input.youtubePlaylistId === "string" && input.youtubePlaylistId.trim() ? input.youtubePlaylistId.trim() : null,
				});
				break;
			case "retry-publication":
				await call(RETRY_PUBLICATION, { reviewId: String(input.reviewId) });
				break;
			default:
				return badRequest("Unknown action");
		}
		return Response.json({ ok: true });
	} catch (error) {
		return failure(error);
	}
};
