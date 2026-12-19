import type { APIRoute } from "astro";
import { env } from "cloudflare:workers";
import type { StudioEnv } from "../../../env";
import {
	getCloudBroadcastStatus,
	startCloudBroadcast,
	stopCloudBroadcast,
	StudioBroadcastError,
} from "../../../server/broadcast";
import { json, requestHasAllowedOrigin } from "../../../server/http";

function errorResponse(error: unknown): Response {
	if (error instanceof StudioBroadcastError) {
		return json({ code: error.code, error: error.message }, error.status);
	}
	throw error;
}

export const GET: APIRoute = async ({ locals, url }) => {
	if (!locals.user) {
		return json({ error: "Sign in with rawkode.academy identity." }, 401);
	}
	const sessionId = url.searchParams.get("sessionId")?.trim() ?? "";
	if (!sessionId) return json({ error: "sessionId is required." }, 400);
	try {
		const response = json(await getCloudBroadcastStatus(env as StudioEnv, locals.user, sessionId));
		response.headers.set("Cache-Control", "no-store");
		return response;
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
	const body = (await request.json().catch(() => null)) as {
		action?: "start" | "stop" | "status";
		destinationIds?: string[];
		sessionId?: string;
	} | null;
	if (!body?.sessionId || !body.action) {
		return json({ error: "sessionId and action are required." }, 400);
	}
	try {
		if (body.action === "start") {
			return json(
				await startCloudBroadcast(env as StudioEnv, locals.user, {
					destinationIds: Array.isArray(body.destinationIds)
						? body.destinationIds.filter((id): id is string => typeof id === "string")
						: undefined,
					origin: new URL(request.url).origin,
					sessionId: body.sessionId,
				}),
			);
		}
		if (body.action === "stop") {
			return json(await stopCloudBroadcast(env as StudioEnv, locals.user, body.sessionId));
		}
		if (body.action === "status") {
			return json(await getCloudBroadcastStatus(env as StudioEnv, locals.user, body.sessionId));
		}
		return json({ error: "action must be start, stop, or status." }, 400);
	} catch (error) {
		return errorResponse(error);
	}
};
