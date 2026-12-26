import type { APIRoute } from "astro";
import { env } from "cloudflare:workers";
import type { StudioEnv } from "../../../env";
import {
	cancelStudioInvite,
	getStudioGuestControlState,
	readmitStudioGuest,
	removeStudioGuest,
} from "../../../server/guest-control";
import {
	json,
	operationErrorResponse,
	requestHasAllowedOrigin,
} from "../../../server/http";

export const GET: APIRoute = async ({ locals, url }) => {
	if (!locals.user) {
		return json({ error: "Sign in with rawkode.academy identity." }, 401);
	}
	const sessionId = url.searchParams.get("sessionId");
	if (!sessionId) return json({ error: "sessionId is required." }, 400);

	try {
		return json(
			await getStudioGuestControlState(env as StudioEnv, locals.user, sessionId),
		);
	} catch (error) {
		const response = operationErrorResponse(error);
		if (response) return response;
		throw error;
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
		action?: unknown;
		cancelInvites?: unknown;
		inviteId?: unknown;
		sessionId?: unknown;
		userId?: unknown;
	} | null;
	if (typeof body?.sessionId !== "string" || !body.sessionId) {
		return json({ error: "sessionId is required." }, 400);
	}
	const { sessionId } = body;

	try {
		if (body.action === "cancel-invite" && typeof body.inviteId === "string") {
			await cancelStudioInvite(env as StudioEnv, locals.user, {
				inviteId: body.inviteId,
				sessionId,
			});
			return json({ ok: true });
		}
		if (body.action === "remove" && typeof body.userId === "string") {
			return json(await removeStudioGuest(env as StudioEnv, locals.user, {
				cancelInvites: body.cancelInvites === true,
				sessionId,
				userId: body.userId,
			}));
		}
		if (body.action === "readmit" && typeof body.userId === "string") {
			await readmitStudioGuest(env as StudioEnv, locals.user, {
				sessionId,
				userId: body.userId,
			});
			return json({ ok: true });
		}
		return json({ error: "A valid action and its target are required." }, 400);
	} catch (error) {
		const response = operationErrorResponse(error);
		if (response) return response;
		throw error;
	}
};
