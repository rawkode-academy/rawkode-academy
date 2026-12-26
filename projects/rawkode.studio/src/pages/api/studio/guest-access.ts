import type { APIRoute } from "astro";
import { env } from "cloudflare:workers";
import type { StudioEnv } from "../../../env";
import { getStudioGuestAccess } from "../../../server/guest-control";
import { json, operationErrorResponse } from "../../../server/http";

/** Tells a guest whose room closed whether they were removed. */
export const GET: APIRoute = async ({ locals, url }) => {
	if (!locals.user) {
		return json({ error: "Sign in with rawkode.academy identity." }, 401);
	}
	const sessionId = url.searchParams.get("sessionId");
	if (!sessionId) return json({ error: "sessionId is required." }, 400);

	try {
		const { removed } = await getStudioGuestAccess(
			env as StudioEnv,
			locals.user,
			sessionId,
		);
		return json({ removed });
	} catch (error) {
		const response = operationErrorResponse(error);
		if (response) return response;
		throw error;
	}
};
