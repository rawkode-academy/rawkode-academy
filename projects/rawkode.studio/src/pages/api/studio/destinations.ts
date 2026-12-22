import type { APIRoute } from "astro";
import { env } from "cloudflare:workers";
import type { StudioEnv } from "../../../env";
import {
	createStudioDestination,
	deleteStudioDestination,
	listSessionDestinations,
	listStudioDestinations,
	PLATFORM_RTMP_DEFAULTS,
	setSessionDestinationSelection,
	StudioDestinationError,
	updateStudioDestination,
} from "../../../server/destinations";
import { json, requestHasAllowedOrigin } from "../../../server/http";

function errorResponse(error: unknown): Response {
	if (error instanceof StudioDestinationError) {
		return json({ code: error.code, error: error.message }, error.status);
	}
	throw error;
}

export const GET: APIRoute = async ({ locals, url }) => {
	if (!locals.user) {
		return json({ error: "Sign in with rawkode.academy identity." }, 401);
	}
	const sessionId = url.searchParams.get("sessionId")?.trim();
	try {
		if (sessionId) {
			return json({
				destinations: await listSessionDestinations(env as StudioEnv, locals.user, sessionId),
				platforms: PLATFORM_RTMP_DEFAULTS,
			});
		}
		return json({
			destinations: await listStudioDestinations(env as StudioEnv, locals.user),
			platforms: PLATFORM_RTMP_DEFAULTS,
		});
	} catch (error) {
		return errorResponse(error);
	}
};

export const POST: APIRoute = async ({ locals, request }) => {
	if (!locals.user) {
		return json({ error: "Sign in with rawkode.academy identity." }, 401);
	}
	if (!requestHasAllowedOrigin(request)) {
		return json({ error: "Cross-origin Studio mutations are not allowed." }, 403);
	}
	const body = (await request.json().catch(() => null)) as Record<string, unknown> | null;
	const action = typeof body?.action === "string" ? body.action : "";
	try {
		switch (action) {
			case "create":
				return json({
					destination: await createStudioDestination(env as StudioEnv, locals.user, {
						defaultEnabled: body?.defaultEnabled,
						name: body?.name,
						platform: body?.platform,
						rtmpUrl: body?.rtmpUrl,
						streamKey: body?.streamKey,
					}),
				});
			case "update":
				return json({
					destination: await updateStudioDestination(env as StudioEnv, locals.user, {
						defaultEnabled: body?.defaultEnabled,
						id: body?.id,
						name: body?.name,
						platform: body?.platform,
						rtmpUrl: body?.rtmpUrl,
						streamKey: body?.streamKey,
					}),
				});
			case "delete":
				await deleteStudioDestination(env as StudioEnv, locals.user, body?.id);
				return json({ deleted: true });
			case "toggle-session": {
				if (typeof body?.sessionId !== "string" || !body.sessionId.trim()) {
					return json({ error: "sessionId is required." }, 400);
				}
				return json({
					destinations: await setSessionDestinationSelection(env as StudioEnv, locals.user, {
						destinationId: body.destinationId,
						enabled: body.enabled,
						sessionId: body.sessionId,
					}),
				});
			}
			default:
				return json({ error: "Unknown destination action." }, 400);
		}
	} catch (error) {
		return errorResponse(error);
	}
};
