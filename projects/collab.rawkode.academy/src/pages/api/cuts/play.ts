import type { APIRoute } from "astro";
import { env } from "cloudflare:workers";
import { playUrl } from "../../../lib/drafts.ts";
import { gql } from "../../../lib/gateway.ts";
import { REVIEW_CUTS, type ReviewCutsData } from "../../../lib/queries.ts";
import { failure } from "../../../lib/respond.ts";
import { scopeFor, sees } from "../../../lib/scope.ts";

/**
 * A fresh playback URL for one cut. The review is read as the signed-in member,
 * so the subgraph's canView decides; the URL works for five minutes and the
 * player asks again before it lapses or when playback fails.
 */
export const GET: APIRoute = async ({ url, locals }) => {
	const session = locals.session!;
	const id = url.searchParams.get("review") ?? "";
	const version = Number(url.searchParams.get("cut"));
	try {
		const { review } = await gql<ReviewCutsData>(env, session.accessToken, REVIEW_CUTS, { id });
		const cut = review?.versions.find((v) => v.version === version);
		if (!review || !cut?.storageKey || !sees(scopeFor(session), review.collaborator.organizationId)) {
			return Response.json({ error: "Not found" }, { status: 404 });
		}
		return Response.json(await playUrl(env, cut.storageKey));
	} catch (error) {
		return failure(error);
	}
};
